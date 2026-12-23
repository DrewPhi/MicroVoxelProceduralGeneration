//! The editor worker owns the draft. The viewer only sees completed revisions.
//! Playing forks that revision. Discard the entire play session on return.
use super::{checkpoint, Adapter, Camera, Editor, Mining, Result, Session, World};
use crate::Viewer;
use frontier_runtime::{editor::Command, project::Query, simulation};
use serde_json::{json, Value};
use std::{
    env,
    path::PathBuf,
    sync::mpsc::{self, Receiver, SyncSender},
    thread,
};
use winit::{
    event::{ElementState, WindowEvent},
    keyboard::{KeyCode, PhysicalKey},
};

#[path = "studio_agent.rs"]
mod agent;
#[path = "studio_ui.rs"]
mod ui;

pub(crate) fn enabled() -> bool {
    env::var_os("FRONTIER_STUDIO").is_some()
}

struct Snapshot {
    session: Session,
    world: World,
    mining: Mining,
}
struct Response {
    data: Value,
    scene: Option<Box<Snapshot>>,
    note: String,
}
enum Work {
    Command(Value),
    Pick([f64; 3], glam::Vec3),
    Refresh,
    Save,
    Play,
}
fn validate(mut request: Value, version: u64, remote: bool) -> Result<Command> {
    if request.to_string().len() > 1 << 20 {
        return Err("Command too large".into());
    }
    if matches!(
        request["op"].as_str(),
        Some("transaction" | "blast" | "wind" | "drive")
    ) {
        if !remote {
            request["if_version"] = json!(version);
        }
        if request["if_version"].as_u64() != Some(version) {
            return Err("Stale edit. Inspect the latest revision first.".into());
        }
    }
    let cmd: Command = serde_json::from_value(request)?;
    if matches!(cmd,Command::Step{ticks} if ticks>600) {
        return Err("Advance at most 600 ticks at a time".into());
    }
    Ok(cmd)
}
fn pick(
    session: &Session,
    world: &World,
    mining: &Mining,
    eye: [f64; 3],
    dir: glam::Vec3,
) -> Result<Value> {
    let mut limit = 256.;
    let mut selected = Value::Null;
    for b in &mining.detached {
        if let Some(h) = b.ray(eye.into(), dir, limit) {
            limit = h.distance;
            selected = json!({"body_id":mining.project_label(b.id),"body_cell":[h.cell.x,h.cell.y,h.cell.z],"material":format!("{:?}",h.material).to_ascii_lowercase(),"distance_m":limit});
        }
    }
    if let Some(h) = frontier_world::raycast(world, eye, dir.as_dvec3().to_array(), limit) {
        let a = session.origin;
        let at = [h.cell.x - a.x, h.cell.y - a.y, h.cell.z - a.z];
        selected = session.query(world, Query::Cell { at })?["result"].take();
        selected["normal"] = json!(h.normal);
        selected["distance_m"] = json!(h.distance);
    }
    Ok(selected)
}

fn worker(
    mut session: Session,
    mut world: World,
    rx: Receiver<(Work, bool)>,
    tx: SyncSender<Response>,
) -> Result<()> {
    let path = PathBuf::from(env::var_os("FRONTIER_STUDIO").ok_or("missing draft path")?);
    let fresh = (session.clone(), world.clone());
    let mut mining = Mining::new(true);
    let mut host = Adapter {
        mining: &mut mining,
        scene: Camera::fixture(),
    };
    let mut editor = Editor::new(&mut session, &mut world, &mut host)?;
    let mut version = 0;
    let mut dirty = false;
    for (job, remote) in rx {
        let result = (|| -> Result<Response> {
            let play = matches!(job, Work::Play);
            let refresh = matches!(job, Work::Refresh);
            let save = matches!(job, Work::Save);
            let mut note = String::new();
            let mut data = match job {
                Work::Command(value) => {
                    let cmd = validate(value, version, remote)?;
                    editor.execute(cmd)?
                }
                Work::Pick(from, dir) => {
                    let (s, w, a) = editor.view();
                    json!({"ok":true,"version":version,"selection":pick(s,w,a.mining,from,dir)?})
                }
                _ => json!({"ok":true,"version":version,"tick":editor.view().0.completed_ticks()}),
            };
            let changed = version != data["version"].as_u64().unwrap_or(version);
            version = data["version"].as_u64().unwrap_or(version);
            let (s, w, a) = editor.view();
            if changed || save {
                match checkpoint::save(&path, s, w, a.mining) {
                    Ok(()) => {
                        dirty = false;
                        note = "Saved".into();
                    }
                    Err(e) => {
                        dirty = true;
                        note = format!("Unsaved · {e}");
                    }
                }
            }
            data["unsaved"] = json!(dirty);
            let scene = if changed || refresh || play {
                let mut m = Mining::new(true);
                let (session, world) = if play {
                    // Restore a complete fork, including clocks and contact data.
                    let (mut staged, mut base) = fresh.clone();
                    let bytes = frontier_runtime::editor::Dynamics::snapshot(a, s, w)?;
                    checkpoint::decode(&bytes, &mut staged, &mut base, &mut m)?;
                    (staged, base)
                } else {
                    m.detached = a.mining.detached.clone();
                    (s.clone(), w.clone())
                };
                Some(Box::new(Snapshot {
                    session,
                    world,
                    mining: m,
                }))
            } else {
                None
            };
            Ok(Response { data, scene, note })
        })();
        let response = result.unwrap_or_else(|e| Response {
            data: json!({"ok":false,"version":version,"error":e.to_string()}),
            note: e.to_string(),
            scene: None,
        });
        if tx.send(response).is_err() {
            break;
        }
    }
    Ok(())
}

pub(crate) struct Studio {
    requests: SyncSender<(Work, bool)>,
    results: Receiver<Response>,
    pending: bool,
    fork: bool,
    playing: bool,
    stop: bool,
    saved_camera: Option<Camera>,
    datum: glam::DVec3,
    camera: Option<Camera>,
    confirm_close: bool,
    look: egui::Vec2,
    move_by: glam::Vec3,
    home: bool,
    select: Option<glam::Vec2>,
    name: String,
    message: String,
    version: u64,
    tick: u64,
    undo: u64,
    redo: u64,
    selection: Value,
    field: String,
    transcript: Vec<(String, String)>,
    expanded: bool,
    help: bool,
    agent: Option<agent::Client>,
    busy: bool,
    tool: Option<Value>,
    answering: bool,
    unsaved: bool,
}
impl Studio {
    pub(crate) fn new(session: Session, world: World) -> Result<Self> {
        let datum = session.origin.center_m().into();
        let (requests, rx) = mpsc::sync_channel(1);
        let (tx, results) = mpsc::sync_channel(1);
        let name = PathBuf::from(env::var_os("FRONTIER_PROJECT").unwrap_or_default())
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        thread::Builder::new()
            .name("Studio draft".into())
            .spawn(move || {
                if let Err(e) = worker(session, world, rx, tx.clone()) {
                    let _ = tx.send(Response {
                        data: json!({"ok":false}),
                        note: format!("Cannot open draft · {e}"),
                        scene: None,
                    });
                }
            })?;
        let mut s = Self {
            requests,
            results,
            pending: false,
            fork: false,
            playing: false,
            stop: false,
            saved_camera: None,
            datum,
            confirm_close: false,
            camera: None,
            look: egui::Vec2::ZERO,
            move_by: glam::Vec3::ZERO,
            home: false,
            select: None,
            name,
            message: "Opening…".into(),
            version: 0,
            tick: 0,
            undo: 0,
            redo: 0,
            selection: Value::Null,
            field: String::new(),
            transcript: Vec::new(),
            expanded: false,
            help: false,
            agent: None,
            busy: false,
            tool: None,
            answering: false,
            unsaved: false,
        };
        s.send(Work::Refresh);
        Ok(s)
    }
    pub(crate) fn editing(&self) -> bool {
        !self.playing
    }
    fn send(&mut self, job: Work) {
        if self.pending || self.playing {
            return;
        }
        self.confirm_close = false;
        self.fork = matches!(job, Work::Play);
        if self.requests.try_send((job, self.tool.is_some())).is_ok() {
            self.pending = true;
        } else {
            self.message = "Draft unavailable".into();
        }
    }
    fn command(&mut self, v: Value) {
        self.send(Work::Command(v))
    }
    fn play(&mut self) {
        if !self.unsaved && !self.busy && !self.pending {
            self.send(Work::Play)
        }
    }
    pub(crate) fn handle(&mut self, event: &WindowEvent) -> bool {
        if matches!(event, WindowEvent::CloseRequested) {
            if self.pending {
                self.message = "Finishing current operation. Close again when complete.".into();
                return true;
            }
            if self.unsaved && !self.confirm_close {
                self.message =
                    "Save failed. Type /save to retry or close again to discard changes.".into();
                self.confirm_close = true;
                return true;
            }
        }
        if let WindowEvent::KeyboardInput { event, .. } = event {
            if event.physical_key == PhysicalKey::Code(KeyCode::F5)
                || (self.playing && event.physical_key == PhysicalKey::Code(KeyCode::Escape))
            {
                if !event.repeat && event.state == ElementState::Pressed {
                    if self.playing {
                        self.stop = true;
                    } else {
                        self.play();
                    }
                }
                return true;
            }
        }
        false
    }
}

impl Viewer {
    pub(crate) fn studio_frame(&mut self) -> bool {
        let Some(studio) = self.settings_ui.as_mut().and_then(|ui| ui.studio.as_mut()) else {
            return false;
        };
        let mut grab = None;
        if studio.stop {
            studio.stop = false;
            studio.playing = false;
            studio.send(Work::Refresh);
            if let Some(eye) = studio.saved_camera.take() {
                self.camera = eye;
            }
            grab = Some(false);
        }
        if studio.pending {
            match studio.results.try_recv() {
                Ok(response) => {
                    studio.pending = false;
                    if let Some(scene) = response.scene {
                        let Snapshot {
                            session,
                            world,
                            mining,
                        } = *scene;
                        self.world = world;
                        self.mining = Some(mining);
                        if let Some(host) = &mut self.project {
                            host.session = session;
                            host.schedule = simulation::Schedule::new(None);
                        }
                        if studio.fork {
                            studio.playing = true;
                            studio.saved_camera = Some(self.camera);
                            grab = Some(true);
                        }
                    }
                    studio.fork = false;
                    studio.accept(response.data, response.note);
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    studio.pending = false;
                    studio.message = "Draft unavailable".into();
                }
                _ => {}
            }
        }
        if !studio.playing {
            if studio.home {
                let session = &self.project.as_ref().unwrap().session;
                self.camera
                    .set_explicit_pose(Some(session.eye), Some(session.target));
                studio.home = false;
            }
            let delta = std::mem::take(&mut studio.look);
            self.camera.yaw -= delta.x * 0.004;
            self.camera.pitch = (self.camera.pitch - delta.y * 0.004).clamp(-1.56, 1.56);
            let shift = std::mem::take(&mut studio.move_by);
            let forward = self.camera.direction();
            self.camera.position += (shift.x * forward.cross(self.camera.view_up())
                + shift.y * glam::Vec3::Y
                + shift.z * forward)
                .as_dvec3();
            studio.camera = Some(self.camera);
            if let Some(point) = studio.select.take() {
                let dir = self
                    .camera
                    .pointer_ray(point, self.width as f32 / self.height.max(1) as f32);
                studio.send(Work::Pick(self.camera.position.to_array(), dir));
            }
            studio.pump();
        }
        let editing = studio.editing();
        if let Some(grab) = grab {
            self.keys.clear();
            self.grab(grab);
        }
        editing
    }
}
