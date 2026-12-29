//! Teleport readiness, terrain preparation, streaming and publication.
use super::*;

impl Viewer {
    pub(crate) fn begin_teleport(&mut self, destination: [f64; 2]) -> Result<()> {
        self.game.player_edit.cancel();
        let Some(stream) = &mut self.hybrid_stream else {
            return Ok(());
        };
        self.teleport_start_jobs = stream.native.metrics().jobs;
        self.teleport_start_upload = self
            .gpu
            .as_ref()
            .and_then(|g| g.hybrid.as_ref())
            .map_or(0, |g| g.upload_bytes);
        let id = stream.request_teleport(destination)?;
        let mut target = self.game.camera.clone();
        target.position = DVec3::new(
            destination[0],
            self.game.world.height_m(destination[0], destination[1]) + 1.7,
            destination[1],
        );
        self.pending_teleport = Some((id, target, Instant::now()));
        self.route = frontier_runtime::routes::Route::Stationary;
        self.keys.clear();
        if let Some(window) = &self.window {
            window.set_title("Frontier — preparing teleport destination");
        }
        Ok(())
    }
    pub(crate) fn poll_terrain(&mut self) {
        if let (Some(view), Some(gpu)) = (&mut self.adaptive_view, &mut self.gpu) {
            let (width, height) = self
                .atmosphere
                .as_ref()
                .map_or((self.width, self.height), |a| a.dimensions());
            if let Err(error) = view.poll(gpu, self.game.camera, width, height) {
                self.error = Some(error);
            }
            return;
        }
        if let Some(stream) = &mut self.hybrid_stream {
            if let Err(error) = stream.poll(
                [self.game.camera.position.x, self.game.camera.position.z],
                !self.terrain_static,
            ) {
                self.error = Some(error);
                return;
            }
            let desired = stream.native.desired_center();
            // Native desired_revision is a camera/cover transaction epoch, not
            // a change to canonical source content.
            let native_epoch = stream.native.desired_revision();
            let source_revision = self.game.world.revision();
            let mut pages_ready = true;
            if let Some(pages) = &mut self.page_stream {
                pages.request(desired, source_revision, native_epoch);
                if self.page_pending.as_ref().is_some_and(|c| {
                    !c.matches(desired, source_revision, native_epoch, self.page_spacing)
                }) {
                    self.page_pending = None;
                }
                if let Some(cover) = pages.poll() {
                    self.page_pending = Some(cover);
                }
                pages_ready = self.page_pending.as_ref().is_some_and(|c| {
                    c.matches(desired, source_revision, native_epoch, self.page_spacing)
                }) || self
                    .gpu
                    .as_ref()
                    .and_then(|g| g.pages.as_ref())
                    .is_some_and(|p| {
                        p.center == page_terrain::snapped_center(desired, self.page_spacing)
                            && p.source_revision == source_revision
                    });
            }
            if let Some(gpu) = &mut self.gpu {
                if let (Some(hybrid), Some(terrain)) = (&mut gpu.hybrid, &mut gpu.terrain) {
                    if !hybrid.has_pending() {
                        if let Some(ready) = stream.ready.take() {
                            if ready.native.center == stream.native.desired_center() {
                                if let Err(error) = hybrid.stage(ready) {
                                    self.error = Some(error);
                                    return;
                                }
                            } else {
                                stream.discard(ready);
                            }
                        }
                    }
                    if pages_ready
                        && hybrid.upload(
                            &gpu.device,
                            &gpu.queue,
                            &gpu.native_layout,
                            terrain,
                            stream.native.desired_center(),
                            stream.native.desired_revision(),
                        )
                    {
                        if let Some(cover) = self.page_pending.take() {
                            if let Some(pages) = &mut gpu.pages {
                                pages.upload(&gpu.queue, &cover);
                            }
                        }
                        stream.published(hybrid.center());
                    }
                    // Edits can invalidate derived pages without creating a new
                    // native camera transaction. Do not strand that refresh:
                    // its existing native owner is already coherent and current.
                    if self.page_pending.as_ref().is_some_and(|cover| {
                        cover.can_publish(
                            source_revision,
                            self.page_spacing,
                            (hybrid.center(), hybrid.revision()),
                            (desired, native_epoch),
                        )
                    }) {
                        if let (Some(cover), Some(pages)) =
                            (self.page_pending.take(), &mut gpu.pages)
                        {
                            pages.upload(&gpu.queue, &cover);
                        }
                    }
                }
            }
            if self
                .pending_teleport
                .as_ref()
                .is_some_and(|(id, _, _)| stream.teleport_ready(*id))
            {
                let (id, camera, started) = self.pending_teleport.take().unwrap();
                self.game.camera = camera;
                stream.finish_teleport(id);
                self.teleport_count += 1;
                self.teleport_last_ms = started.elapsed().as_secs_f64() * 1000.;
                let jobs = stream.native.metrics().jobs - self.teleport_start_jobs;
                let upload = self
                    .gpu
                    .as_ref()
                    .and_then(|g| g.hybrid.as_ref())
                    .map_or(0, |g| g.upload_bytes)
                    - self.teleport_start_upload;
                self.teleport_records.push(format!(
                    "{{\"readiness_ms\":{},\"native_jobs\":{},\"native_upload_bytes\":{}}}",
                    self.teleport_last_ms, jobs, upload
                ));
                self.next_teleport_seconds = self.route_started.elapsed().as_secs_f64() + 2.;
                eprintln!(
                    "teleport {} ready in {:.1}ms at {:?}",
                    id, self.teleport_last_ms, self.game.camera.position
                );
                if let Some(window) = &self.window {
                    window.set_title("Frontier — destination ready");
                }
            }
            return;
        }
        let Some(streamer) = &mut self.terrain_streamer else {
            return;
        };
        if !self.terrain_static {
            streamer.request([self.game.camera.position.x, self.game.camera.position.z]);
        }
        if let Some(update) = streamer.poll() {
            if let Some(gpu) = &mut self.gpu {
                if let Some(terrain) = &mut gpu.terrain {
                    let started = Instant::now();
                    let upload_bytes = terrain.upload(&gpu.queue, &update);
                    self.terrain_upload_ms += started.elapsed().as_secs_f64() * 1000.;
                    self.terrain_uploads += 1;
                    self.terrain_upload_bytes += upload_bytes;
                }
            }
        }
    }
}
