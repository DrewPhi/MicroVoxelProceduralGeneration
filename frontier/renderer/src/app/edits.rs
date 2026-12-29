//! Interaction, placement and asynchronous edit publication.
use super::*;

impl Viewer {
    pub(crate) fn player_mouse(&mut self, button: MouseButton, state: ElementState) {
        if self.queued_player_action.is_some() {
            self.game.player_edit.message = "Action waiting for water step".into();
            return;
        }
        let Some(live) = &self.game.live_water else {
            return;
        };
        let native = self.gpu.as_ref().and_then(|gpu| gpu.naadf.as_ref());
        let transaction = match (button, state) {
            (MouseButton::Left, ElementState::Pressed) => {
                self.game.player_edit
                    .begin(&self.game.world, live.inventory(), self.game.camera, native);
                None
            }
            (MouseButton::Left, ElementState::Released) => {
                self.game.player_edit
                    .release(&self.game.world, live.inventory(), self.game.camera, native)
            }
            (MouseButton::Right, ElementState::Pressed) => self.game.player_edit.placement(
                &self.game.world,
                live.inventory(),
                self.game.camera,
                matches!(live, discrete_water_live::WaterDriver::Discrete(_)),
                native,
            ),
            _ => None,
        };
        if let Some(transaction) = transaction {
            if !self.transaction_visible(&transaction) {
                self.game.player_edit.message = "Terrain target changed or obstructed".into();
                return;
            }
            let Some(live) = &mut self.game.live_water else {
                return;
            };
            match live.apply_player_transaction(&mut self.game.world, &transaction, |c| {
                native.is_some_and(|n| n.owns_native_edit_cell(c))
            }) {
                Ok(bodies) => {
                    self.game.receive_structural_bodies(bodies);
                    self.game.player_edit.message = format!("Committed action {}", transaction.sequence)
                }
                Err("Water step pending; retry edit") => {
                    self.queued_player_action = Some((transaction, Instant::now(), self.game.camera));
                    self.game.player_edit.message = "Action queued for water step (up to 500 ms)".into();
                }
                Err(message) => self.game.player_edit.message = message.into(),
            }
        }
    }
    // Recheck the original face when a water step defers the commit.
    // Neither small camera motion nor a moving hull changes terrain revision.
    pub(crate) fn transaction_visible(&self, tx: &frontier_world::edit::EditTransaction) -> bool {
        let (eye, dir) = camera::pick_ray(&self.game.world, self.game.camera);
        let Some(hit) = frontier_world::raycast_solid(
            &self.game.world, eye.to_array(), dir.as_dvec3().to_array(), self.game.player_edit.settings.reach_m,
        ) else { return false };
        let Some(&(first, _)) = tx.expected.first() else { return false };
        let place = tx.place.map(|_| first);
        let target = if place.is_some() { player_edit::neighbor(hit) } else { Some(hit.cell) };
        target == Some(first)
            && self.gpu.as_ref().and_then(|g| g.naadf.as_ref())
                .is_some_and(|n| n.owns_native_edit_cell(hit.cell))
            && !self.actors_block_edit(eye, dir, hit.distance, place)
    }
    pub(crate) fn retry_queued_player_action(&mut self) {
        let Some((transaction, queued, pose)) = self.queued_player_action.take() else {
            return;
        };
        let moved = pose.position.distance(self.game.camera.position) > 0.25
            || pose.direction().dot(self.game.camera.direction()) < 0.98;
        let valid = transaction.expected.iter().all(|&(c, _)| {
            player_edit::reachable(c, self.game.camera, self.game.player_edit.settings.reach_m)
        });
        if queued.elapsed().as_secs_f64() > 0.5
            || moved
            || !valid
            || !self.grabbed
            || self.pending_teleport.is_some()
            || !self.transaction_visible(&transaction)
        {
            self.game.player_edit.message = "Queued action expired or player moved; retry edit".into();
            return;
        }
        let Some(live) = &mut self.game.live_water else {
            return;
        };
        let native = self.gpu.as_ref().and_then(|g| g.naadf.as_ref());
        if live
            .static_world()
            .is_some_and(|source| !native.is_some_and(|n| n.ready_for_water_source(source)))
        {
            self.queued_player_action = Some((transaction, queued, pose));
            return;
        }
        match live.apply_player_transaction(&mut self.game.world, &transaction, |c| {
            native.is_some_and(|n| n.owns_native_edit_cell(c))
        }) {
            Ok(bodies) => {
                self.game.receive_structural_bodies(bodies);
                self.game.player_edit.message =
                    format!("Committed queued action {}", transaction.sequence)
            }
            Err("Water step pending; retry edit") => {
                self.queued_player_action = Some((transaction, queued, pose))
            }
            Err(message) => self.game.player_edit.message = message.into(),
        }
    }
    pub(crate) fn actors_block_edit(&self, eye: DVec3, dir: Vec3, distance: f64, place: Option<Cell>) -> bool {
        if place.is_some_and(|c| player_edit::intersects_body(
            c, self.visual_settings.walking.then_some(&self.game.walking), self.game.camera.position,
        )) || self.game.mining.as_ref().is_some_and(|m| m.blocks_edit(eye, dir, distance, place, &self.game.destruction.bodies)) {
            return true;
        }
        let reach = shared_world::Reach::near(eye, self.game.rowing.as_ref(), self.game.parked_aircraft.as_ref());
        reach.blocked(eye, dir, distance) || place.is_some_and(|c| reach.overlaps(c))
    }
    pub(crate) fn pick_edit_target(&self, place: bool) -> Option<Cell> {
        let (eye, dir) = camera::pick_ray(&self.game.world, self.game.camera);
        let origin = eye.to_array();
        let direction = dir.as_dvec3().to_array();
        let pending = self.pending_edit.is_some();
        let (cell, distance) = if self.game.world.is_highlands() || self.game.world.is_empty_source() {
            edit_target_in(&self.game.world, origin, direction, place, pending, |_| true)
        } else if let Some(rolling) = self.gpu.as_ref().and_then(|gpu| gpu.rolling.as_ref()) {
            edit_target_in(&self.game.world, origin, direction, place, pending, |cell| {
                rolling.owns_column(cell)
            })
        } else if self.game.live_water.is_some() {
            edit_target_in(&self.game.world, origin, direction, place, pending, |cell| {
                self.gpu
                    .as_ref()
                    .and_then(|gpu| gpu.naadf.as_ref())
                    .is_some_and(|native| native.owns_native_edit_cell(cell))
            })
        } else {
            edit_target(&self.game.world, origin, direction, place, pending)
        }?;
        (!self.actors_block_edit(eye, dir, distance, place.then_some(cell))).then_some(cell)
    }
    pub(crate) fn edit(&mut self, place: bool) {
        if self.rolling_terrain {
            if let Some(cell) = self.pick_edit_target(place) {
                if place && self.game.world.contains_water(cell) {
                    let Some(water) = &mut self.game.play_water else { return };
                    if let Err(error) = water.place_channel_stone(&mut self.game.world, cell) {
                        eprintln!("Wet placement rejected: {error}");
                        return;
                    }
                } else {
                    self.game.world.set(cell, if place { Material::Stone } else { Material::Air });
                }
                self.game.mining.get_or_insert_with(Default::default).terrain_changed(
                    &self.game.world, vec![cell], Vec3::ZERO);
            }
            return;
        }
        if self.game.live_water.is_none()
            && self.game.world.fbm_terrain().is_some()
            && self.game.world.topology_base_cells().is_none()
        {
            eprintln!(
                "FBM comparison scenes have edits disabled; use --scene fixture for exact editing"
            );
            return;
        }
        let Some(cell) = self.pick_edit_target(place) else {
            return;
        };
        if let Some(live) = &mut self.game.live_water {
            let bodies = live.edit_with_support(
                &mut self.game.world,
                cell,
                if place {
                    Material::Stone
                } else {
                    Material::Air
                },
            );
            self.game.receive_structural_bodies(bodies);
            return;
        }
        let mut snapshot = self.game.world.clone();
        snapshot.set(
            cell,
            if place {
                Material::Stone
            } else {
                Material::Air
            },
        );
        let bodies = snapshot.detach_unsupported_voxels(&[cell]);
        self.queue_edit(
            snapshot,
            if place { "place" } else { "remove" },
            Instant::now(),
        );
        self.pending_edit.as_mut().unwrap().detached = bodies;
    }
    pub(crate) fn queue_edit(&mut self, snapshot: World, label: &str, input: Instant) {
        let revision = snapshot.revision();
        let mut pending = if self.game.world.topology_base_cells().is_some() {
            PendingEdit::start_volume(snapshot)
        } else {
            PendingEdit::start_backend(
                snapshot,
                ARENA_MIN,
                ARENA_SIZE,
                self.renderer != "mesh",
                self.renderer == "brick-directional",
            )
        };
        pending.started = input;
        self.pending_edit = Some(pending);
        eprintln!("edit {label}: revision {revision} rebuilding; further edits wait");
    }
    pub(crate) fn drive_edit_test(&mut self) {
        if self.pending_edit.is_some() {
            return;
        }
        let Some(test) = &mut self.edit_test else {
            return;
        };
        if self.route_started.elapsed().as_secs_f64() < test.next_seconds {
            return;
        }
        let input = Instant::now();
        match test.phase {
            0 => {
                let (snapshot, original) = edit_test_addition(&self.game.world);
                test.original = original;
                test.phase = 1;
                test.next_seconds = f64::INFINITY;
                self.queue_edit(snapshot, "test add 1m cube", input);
            }
            1 => {
                let snapshot = edit_test_restore(&self.game.world, &test.original);
                test.phase = 2;
                test.next_seconds = f64::INFINITY;
                self.queue_edit(snapshot, "test restore original materials", input);
            }
            _ => {}
        }
    }
    pub(crate) fn poll_edit(&mut self) {
        let Some(pending) = &self.pending_edit else {
            return;
        };
        match pending.receiver.try_recv() {
            Ok((mesh, revision, build_time, bricks)) => {
                if revision
                    == pending
                        .staged_world
                        .as_ref()
                        .unwrap_or(&self.game.world)
                        .revision()
                {
                    if let Some(gpu) = &mut self.gpu {
                        if let Some(bricks) = &bricks {
                            if let Err(error) =
                                gpu.install_bricks(bricks, brick_skip_mode(&self.renderer))
                            {
                                self.error = Some(error.to_string());
                                return;
                            }
                        } else {
                            gpu.replace_mesh(&mesh);
                        }
                    }
                    if let Some(staged) = &pending.staged_world {
                        self.game.world = staged.clone();
                        if let Some(view) = &mut self.adaptive_view {
                            view.publish_volume_revision(&self.game.world);
                        }
                    }
                    self.edit_published_count += 1;
                    self.edit_build_ms = build_time.as_secs_f64() * 1000.;
                    self.edit_input_to_publish_ms = pending.started.elapsed().as_secs_f64() * 1000.;
                    self.edit_records.push(format!(
                        "{{\"revision\":{},\"build_ms\":{},\"input_to_publish_ms\":{}}}",
                        revision, self.edit_build_ms, self.edit_input_to_publish_ms
                    ));
                    if let Some(test) = &mut self.edit_test {
                        if test.phase == 1 && !test.next_seconds.is_finite() {
                            test.next_seconds = self.route_started.elapsed().as_secs_f64() + 2.;
                        } else if test.phase == 2 {
                            test.phase = 3;
                        }
                    }
                    eprintln!(
                        "published edit revision {}: build {:.3}s, input-to-publish {:.3}s",
                        revision,
                        build_time.as_secs_f64(),
                        pending.started.elapsed().as_secs_f64()
                    );
                    let bodies = std::mem::take(&mut self.pending_edit.as_mut().unwrap().detached);
                    self.game.receive_structural_bodies(bodies);
                } else {
                    eprintln!("discarded obsolete edit mesh revision {}", revision);
                }
                self.pending_edit = None;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                eprintln!("edit mesh worker disconnected");
                self.pending_edit = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => (),
        }
    }
}
