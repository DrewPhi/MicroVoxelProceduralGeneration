//! Native launcher. Start a fresh process for each world because generator,
//! voxel grid and GPU options are set once at engine startup.
use crate::Result;
use egui::{vec2, Color32, RichText};
use frontier_creatures::blueprint::{Blueprint, Controller, MAX_BYTES};
use std::{
    hash::{BuildHasher, RandomState},
    io::Read,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::{Window, WindowId},
};

const MINT: Color32 = Color32::from_rgb(182, 243, 167);
const INK: Color32 = Color32::from_rgb(13, 25, 26);
const PLANES: [&str; 4] = ["da62", "scout", "skyhawk", "sr71"];
const SIZES: [(u32, u32); 3] = [(960, 540), (1280, 720), (1920, 1080)];
const EXPEDITION: usize = 15;
const IMPORT: usize = 16;
const LOOKOUT: usize = 17;
const HANGAR: usize = 18;

#[path = "desktop_creature.rs"]
mod designer;

fn user_dir() -> Result<PathBuf> {
    let root = ["LOCALAPPDATA", "XDG_CACHE_HOME", "HOME", "USERPROFILE"]
        .iter()
        .find_map(std::env::var_os)
        .map(PathBuf::from)
        .ok_or("No writable user folder found")?;
    Ok(root.join(".microvoxel"))
}

#[derive(Clone)]
struct Import {
    source: String,
    name: String,
    habitat: usize,
    key: u32,
    wildlife: Option<frontier_creatures::blueprint::Wildlife>,
}
impl Import {
    fn parse(source: String) -> Result<Self> {
        use frontier_creatures::individual_seed;
        let b = Blueprint::parse(&source)?;
        let (habitat, key) = match b.controller() {
            Controller::Walk => (4, individual_seed(1270969192, 1)),
            Controller::Fly => (8, 3744885251u32 ^ 0x1de8_97ad),
            Controller::Swim => (9, individual_seed(44, 0x6b6f69)),
        };
        // The launcher never installs the file. Carry the same validated
        // definition to the game, even if the file changes after the drop.
        b.build(key, frontier_world::VOXEL_SIZE)?;
        Ok(Self {
            name: b.name().into(),
            source,
            habitat,
            key,
            wildlife: b.wildlife(),
        })
    }
    fn open(path: PathBuf) -> Result<Self> {
        if !path.is_file() || !path.extension().is_some_and(|x| x.eq_ignore_ascii_case("json")) {
            return Err("Drop a creature .json file here.".into());
        }
        let mut text = String::new();
        std::fs::File::open(path)?.take(MAX_BYTES as u64 + 1).read_to_string(&mut text)?;
        Self::parse(text)
    }
}

fn roll() -> u32 {
    // The standard library obtains random keys on all three desktop platforms.
    RandomState::new().hash_one("MicroVoxel Earth") as u32
}

#[derive(Clone)]
struct Launch {
    seed: String,
    imported: Option<Import>,
    tool: usize,
    strength: String,
    spawn: usize,
    plane: usize,
    seat: usize,
    size: usize,
}

impl Default for Launch {
    fn default() -> Self {
        Self {
            seed: String::new(),
            imported: None,
            tool: 2,
            strength: "1".into(),
            spawn: 0,
            plane: 0,
            seat: 0,
            size: 1,
        }
    }
}

impl Launch {
    fn demolition(&self) -> Option<&'static str> {
        match self.spawn {
            LOOKOUT => Some("1"),
            HANGAR => Some("hangar"),
            _ => None,
        }
    }

    fn selected_tool(&self) -> usize {
        if self.demolition().is_some() { 2 } else { self.tool }
    }

    fn preset(&self) -> usize {
        if self.spawn == IMPORT {
            self.imported.as_ref().map_or(IMPORT, |m| {
                if m.wildlife.is_some() {
                    EXPEDITION
                } else {
                    m.habitat
                }
            })
        } else {
            self.spawn
        }
    }
    // The wildlife studies use surveyed locations. Remember any previous
    // wilderness or runway seed while browsing the fixed starting views.
    fn habitat(&self) -> Option<(u32, &'static str, &'static str)> {
        match self.preset() {
            2 | 4 | 6 | 7 => Some((1270969192, "-10531.1308,122.8,-10001.26379", "-10461.1308,101.8,-9931.26379")),
            3 | 9 => Some((44, "-12976,-0.56,45056", "-12976,-0.66,45059.2")),
            8 => Some((3744885251, "11150,6.15,19104", "11219.840115,-9.493448,19173.840115")),
            10 | 11 => Some((3744885251, "11151.8271,6.3125,19224.0745", "11155.5142,5.0125,19228.5517")),
            12 => Some((1270969192, "-10531.1308,122.8,-10001.26379", "-10525.1308,121.2,-9995.26379")),
            13 => Some((3744885251, "11150,6.15,19104", "11157,7.7,19111")),
            14 => Some((44, "-12976,-0.56,45056", "-12976,-0.97,45059.5")),
            5 => Some((1270969192, "-10528.09,122.82,-9998.67", "-10527.08,121.88,-10000.5")),
            _ => None,
        }
    }
    fn validate(&self) -> Result<()> {
        if self.spawn == IMPORT && self.imported.is_none() {
            return Err("Apply a design or drop a creature .json file into this window.".into());
        }
        if self.habitat().is_none() && !self.seed.trim().is_empty() {
            self.seed
                .trim()
                .parse::<u32>()
                .map_err(|_| "Enter a seed from 0 to 4294967295, or clear it for a random seed.")?;
        }
        if self.selected_tool() == 2 {
            self.strength
                .trim()
                .parse::<std::num::NonZeroU64>()
                .map_err(|_| "Bomb strength must be a positive whole number.")?;
        }
        Ok(())
    }

    fn game(&self, seed: u32) -> Result<Command> {
        self.validate()?;
        let seed = self.habitat().map_or(seed, |(seed, ..)| seed);
        let mut cmd = Command::new(std::env::current_exe()?);
        for (key, _) in std::env::vars_os() {
            if key
                .to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("FRONTIER_")
            {
                cmd.env_remove(key);
            }
        }
        for key in [
            "EARTH",
            "HIGHLANDS",
            "PHYSICS_64",
            "OCEAN",
            "WATER_PHYSICAL",
            "IMPACT_JOINTS",
            "JOINT_RECOIL",
            "DESKTOP",
        ] {
            cmd.env(format!("FRONTIER_{key}"), "1");
        }
        let (w, h) = SIZES[self.size];
        cmd.args([
            "--preset",
            "eroded",
            "--native-detail",
            "--vegetation",
            "off",
            "--seed",
            &seed.to_string(),
            "--voxel-size",
            "0.0625",
            "--capture-far",
            "6000",
            "--width",
            &w.to_string(),
            "--height",
            &h.to_string(),
            "--render-scale",
            "1",
            "--msaa",
            "1",
            "--naadf",
            "off",
            "--voxel-filter",
            "off",
            "--native-shading-filter",
            "off",
            "--player-edit",
            "off",
            "--weather",
            "clear",
        ]);
        if self.spawn == IMPORT {
            cmd.env("FRONTIER_DESKTOP_CREATURE", &self.imported.as_ref().unwrap().source);
        }
        if self.spawn == 1 {
            cmd.args([
                "--start-xz",
                "0,0",
                "--aircraft",
                PLANES[self.plane],
                "--flight-parked",
                "--flight-view",
                if self.seat == 1 { "pilot" } else { "chase" },
            ]);
            if self.seat == 0 {
                cmd.arg("--flight-walkup");
            }
        } else if let Some((_, eye, target)) = self.habitat() {
            cmd.env("FRONTIER_HIGHLANDS_EXPLORE", "random")
                .args(["--walk", "off", "--eye", eye, "--target", target]);
            if (10..=14).contains(&self.preset()) {
                cmd.env("FRONTIER_ECOLOGY", "1");
            }
            let (azimuth, elevation) = match self.preset() {
                2 | 7 => {
                    cmd.env("FRONTIER_FOX", if self.spawn == 7 { "16" } else { "1" })
                        .env("FRONTIER_CONURE", "1");
                    ("298", "24")
                }
                3 | 9 | 14 => {
                    cmd.env("FRONTIER_KOI", "1");
                    if self.spawn == 9 { cmd.env("FRONTIER_TROUT", "1"); }
                    ("205", "38")
                }
                8 | 13 => {
                    cmd.env("FRONTIER_CONURE", "1");
                    if self.spawn == 8 { cmd.env("FRONTIER_KINGFISHER", "1"); }
                    ("298", "24")
                }
                10 | 11 => {
                    cmd.env("FRONTIER_WALKERS", "deer,deer,deer,deer,deer,deer");
                    if self.spawn == 10 { cmd.env("FRONTIER_CONURE", "1"); }
                    ("298", "24")
                }
                12 => {
                    cmd.env("FRONTIER_WALKERS", "fox,meerkat,meerkat,meerkat,meerkat");
                    ("298", "24")
                }
                4 => {
                    cmd.env("FRONTIER_WALKERS", "custom");
                    ("298", "24")
                }
                5 => {
                    cmd.env("FRONTIER_BURROW", "1").env("FRONTIER_WALKERS", "meerkat");
                    ("298", "34")
                }
                6 => {
                    cmd.env("FRONTIER_WALKERS", "meerkat,fox,humanoid,deer,spider")
                        .env("FRONTIER_CONURE", "1");
                    ("298", "24")
                }
                _ => unreachable!(),
            };
            cmd.args(["--sun-azimuth", azimuth, "--sun-elevation", elevation]);
        } else {
            if self.preset() == EXPEDITION {
                cmd.env("FRONTIER_EXPEDITION", "1").env("FRONTIER_EXPEDITION_SAVE", "1");
            }
            cmd.env("FRONTIER_HIGHLANDS_EXPLORE", "random")
                .args(["--walk", "off", "--sun-azimuth", "298", "--sun-elevation", "24"]);
        }
        if let Some(range) = self.demolition() {
            cmd.env("FRONTIER_EARTH_DEMOLITION", range);
            if self.spawn == HANGAR {
                cmd.args(["--start-xz", "0,0"]);
            }
        }
        match self.selected_tool() {
            1 => {
                cmd.arg("--red-pickaxe").env("FRONTIER_QUARRY_SAW", "1");
            }
            2 => {
                cmd.env("FRONTIER_EARTH_BOMBS", "1")
                    .env("FRONTIER_BOMB_STRENGTH", self.strength.trim());
            }
            _ => {}
        }
        Ok(cmd)
    }
}

fn artwork(ctx: &egui::Context) -> Result<egui::TextureHandle> {
    let mut reader =
        png::Decoder::new(&include_bytes!("../assets/launcher.png")[..]).read_info()?;
    let mut bytes = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut bytes)?;
    if info.color_type != png::ColorType::Rgba {
        return Err("Expected RGBA launcher artwork".into());
    }
    let image = egui::ColorImage::from_rgba_unmultiplied(
        [info.width as usize, info.height as usize],
        &bytes,
    );
    Ok(ctx.load_texture("Earth / 686158150", image, egui::TextureOptions::LINEAR))
}

fn choices(ui: &mut egui::Ui, value: &mut usize, items: &[&str]) {
    ui.horizontal(|ui| {
        let n = items.len() as f32;
        let w = (ui.available_width() - (n - 1.) * ui.spacing().item_spacing.x) / n;
        for (i, text) in items.iter().enumerate() {
            let active = *value == i;
            let b = egui::Button::new(RichText::new(*text).size(14.).color(if active {
                INK
            } else {
                Color32::WHITE
            }))
            .fill(if active {
                MINT
            } else {
                Color32::from_rgb(39, 53, 55)
            })
            .corner_radius(6);
            if ui.add_sized([w, 34.], b).clicked() {
                *value = i;
            }
        }
    });
}
fn row(ui: &mut egui::Ui, name: &str, body: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            vec2(108., 34.),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.label(
                    RichText::new(name)
                        .strong()
                        .color(Color32::from_rgb(181, 199, 193)),
                );
            },
        );
        ui.vertical(|ui| body(ui));
    });
}

#[derive(Default)]
struct Menu {
    launch: Launch,
    editor: designer::Editor,
    child: Option<Child>,
    status: String,
    error: bool,
    log: PathBuf,
}
impl Menu {
    fn drop_model(&mut self, path: PathBuf) {
        // A bad drop must not silently run the last good definition.
        self.editor = designer::Editor::default();
        self.launch.imported = None;
        self.launch.spawn = IMPORT;
        let result = Import::open(path).and_then(|m| self.editor.install(&mut self.launch, m));
        self.error = result.is_err();
        self.status = result.err().map(|e| e.to_string()).unwrap_or_default();
    }
    fn previewing(&self) -> bool {
        self.child.is_none() && self.launch.spawn == IMPORT && self.editor.animating()
    }
    fn apply_pending(&mut self) -> Result<()> {
        if self.launch.spawn == IMPORT && !self.editor.prompt.trim().is_empty() {
            self.editor.apply(&mut self.launch)?;
        }
        Ok(())
    }

    // Shared by Go and the headless check in extracted release packages.
    fn prepare(&mut self) -> Result<(u32, Command)> {
        self.apply_pending()?;
        self.launch.validate()?;
        let seed = if let Some((seed, ..)) = self.launch.habitat() {
            seed
        } else if self.launch.seed.trim().is_empty() {
            roll()
        } else {
            self.launch.seed.trim().parse()?
        };
        Ok((seed, self.launch.game(seed)?))
    }

    fn start(&mut self) -> Result<()> {
        let (seed, mut cmd) = self.prepare()?;
        let dir = user_dir()?;
        std::fs::create_dir_all(&dir)?;
        self.log = dir.join("latest.log");
        let file = std::fs::File::create(&self.log)?;
        cmd.current_dir(&dir)
            .stdin(Stdio::null())
            .stdout(file.try_clone()?)
            .stderr(file);
        self.child = Some(cmd.spawn()?);
        if self.launch.habitat().is_none() {
            self.launch.seed = seed.to_string();
        }
        self.status = format!("Earth   /   Seed {seed}    ·    Opening in a separate window");
        self.error = false;
        Ok(())
    }
    fn poll(&mut self) {
        let Some(child) = &mut self.child else { return };
        let exit = match child.try_wait() {
            Ok(None) => return,
            other => other,
        };
        self.child = None;
        self.error = !matches!(exit,Ok(Some(s)) if s.success());
        self.status = if self.error {
            let log = std::fs::read_to_string(&self.log).unwrap_or_default();
            let cause = log
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("Could not start the game");
            format!(
                "{}   ·   Log at {}",
                cause.chars().take(125).collect::<String>(),
                self.log.display()
            )
        } else {
            "World closed. Keep the seed to revisit it, or roll a new one.".into()
        };
    }

    fn show(&mut self, ctx: &egui::Context, art: &egui::TextureHandle) {
        egui::CentralPanel::default().frame(egui::Frame::new().fill(INK)).show(ctx,|ui|{
            egui::ScrollArea::vertical().show(ui,|ui|{
                let width=ui.available_width();
                let (area,_)=ui.allocate_exact_size(vec2(width,(width*0.235).min(182.)),egui::Sense::hover());
                if self.launch.spawn!=IMPORT || !self.editor.show_preview(ui,area,self.child.is_none()) {
                    let fraction=area.height()/width*16./9.;
                    let uv=egui::Rect::from_min_size(egui::pos2(0.,0.48-fraction*0.5),egui::vec2(1.,fraction));
                    let p=ui.painter();
                    p.image(art.id(),area,uv,Color32::from_gray(205));
                    let text=area.left_bottom()+vec2(26.,-21.);
                    p.text(text,egui::Align2::LEFT_BOTTOM,"MicroVoxel",egui::FontId::proportional(40.),Color32::WHITE);
                    p.text(text-vec2(0.,51.),egui::Align2::LEFT_BOTTOM,"EARTH    /    6.8 PREVIEW",egui::FontId::monospace(13.),MINT);
                }
                // Leave room for the live editing controls and Go at
                // the initial 656 × 700 window size, including bomb strength.
                let designing = self.launch.spawn == IMPORT;
                egui::Frame::new().inner_margin(if designing {16} else {24}).show(ui,|ui|{
                    ui.spacing_mut().item_spacing=vec2(8.,if designing {6.} else {10.});
                    ui.spacing_mut().interact_size.y=32.;
                    ui.add_enabled_ui(self.child.is_none(),|ui|{
                        let f=&mut self.launch;
                        let mut start = if f.demolition().is_some() { 3 } else { f.spawn.min(2) };
                        row(ui,"Spawn",|ui|choices(ui,&mut start,&["Wilderness","Runway","Wildlife","Build"]));
                        if start == 3 {
                            let mut range = usize::from(f.spawn == HANGAR);
                            row(ui,"Structure",|ui|choices(ui,&mut range,&["Timber lookout","DA62 hangar"]));
                            f.spawn = if range == 1 { HANGAR } else { LOOKOUT };
                        } else if start == 2 {
                            let mut study = if (2..=IMPORT).contains(&f.spawn) { f.spawn-2 } else { 0 };
                            row(ui,"Animals",|ui|{
                                let scenes = [
                                    "Fox + sun conure", "Koi underwater", "Jewel beetle",
                                    "Meerkat digging", "Mixed group + sun conure", "Fox pack + sun conure",
                                    "Kingfisher over flowers", "Rainbow trout underwater",
                                    "Meadow herd + flying flock", "Grazing deer", "Fox hunting meerkats",
                                    "Sun conure flock", "Koi school", "Wildlife expedition · any seed",
                                    f.imported.as_ref().map_or("Creature designer",|m|m.name.as_str())
                                ];
                                ui.horizontal(|ui|{
                                    egui::ComboBox::from_id_salt("animals")
                                        .selected_text(scenes[study])
                                        .width((ui.available_width()-96.).max(120.))
                                        .truncate()
                                        .show_ui(ui,|ui|{
                                            for (index,name) in scenes.iter().enumerate() {
                                                ui.selectable_value(&mut study, index, *name);
                                            }
                                        });
                                    if ui.add_sized([86.,32.],egui::Button::new("Design")).clicked() {
                                        study=IMPORT-2;
                                    }
                                });
                            });
                            f.spawn = study + 2;
                            if f.spawn==IMPORT {
                                self.editor.controls(ui,f,&mut self.status,&mut self.error);
                                if !self.status.is_empty() {
                                    ui.colored_label(if self.error {Color32::LIGHT_RED} else {MINT},&self.status);
                                }
                            }
                        } else {
                            f.spawn = start;
                        }
                        row(ui,"World seed",|ui|{
                            if f.spawn==IMPORT && f.imported.is_none() {
                                ui.label("Apply a design or drop a creature JSON.");
                                return;
                            }
                            if let Some((seed,..))=f.habitat() {
                                ui.label(format!("{seed}    ·    Fixed wildlife location"));
                                return;
                            }
                            ui.horizontal(|ui|{
                                let w=ui.available_width()-95.;
                                ui.add_sized([w,32.],egui::TextEdit::singleline(&mut f.seed).hint_text("Random seed").font(egui::TextStyle::Monospace));
                                if ui.add_sized([86.,32.],egui::Button::new("Roll seed")).clicked(){f.seed=roll().to_string();}
                            });
                        });
                        if f.spawn==1 {
                            row(ui,"Aircraft",|ui|choices(ui,&mut f.plane,&["DA62","Scout","Skyhawk","SR-71"]));
                            row(ui,"Start",|ui|choices(ui,&mut f.seat,&["Beside plane","Cockpit","Chase"]));
                        }
                        if f.demolition().is_none() {
                            row(ui,"Tool",|ui|choices(ui,&mut f.tool,&["Bare hands","Pickaxe + saw","Bomb"]));
                        }
                        if f.selected_tool()==2 {
                            row(ui,"Strength",|ui|{
                                ui.horizontal(|ui|{
                                    ui.add_sized([102.,32.],egui::TextEdit::singleline(&mut f.strength).font(egui::TextStyle::Monospace));
                                    ui.label(if f.spawn==HANGAR {"× thrown bomb volume   ·   roof charge fixed at 125×"} else {"× blast volume"});
                                });
                            });
                        }
                        row(ui,"Resolution",|ui|choices(ui,&mut f.size,&["960 × 540","1280 × 720","1920 × 1080"]));
                        ui.add_space(4.);
                        let hints = if f.spawn==1 && f.seat!=0 {"Shift / Ctrl   throttle     ·     W / S   pitch     ·     C   camera"}
                            else if f.demolition().is_some() {"0   build     ·     K   set corners     ·     F4   fire charge     ·     G   throw bomb"}
                            else if f.tool==2 {"G   throw     ·     G again   detonate     ·     F   walk or fly"}
                            else if f.tool==1 {"Click   swing     ·     Z / X   cut     ·     F   walk or fly"}
                            else {"Click   capture mouse     ·     WASD   move     ·     F   walk or fly"};
                        ui.label(RichText::new(hints).color(MINT).size(14.));
                        if f.spawn==1 {ui.label("V   board or leave a parked plane. Tools work outside.");}
                        if f.spawn==5 {
                            ui.label("Watch from the entrance. A push can interrupt the dig.");
                        } else if f.habitat().is_some() || f.preset()==EXPEDITION {
                            ui.label("Hold Q   zoom    ·    F2   select    ·    Arrows   steer    ·    F3   send    ·    F1   release");
                        }
                        ui.label(if f.spawn == IMPORT && f.preset() == EXPEDITION {"Autosaves on exit. Use this JSON and seed to resume.   F5   save    ·    F9   restore"}
                            else if f.preset() == EXPEDITION {"Autosaves on exit. Use the same seed to resume.   F5   save    ·    F9   restore"}
                            else if f.spawn == HANGAR {"Fresh hangar each session. Save blueprints with Insert in stamp mode."}
                            else if f.spawn == LOOKOUT {"F5   save lookout     ·     F9   restore this seed     ·     F   walk or fly"}
                            else if f.habitat().is_some() {"F5   save     ·     F9   restore     ·     One shared save per world"}
                            else {"Each session starts fresh. Use F5 to save and F9 to restore."});
                        let go=egui::Button::new(RichText::new("Go").strong().size(19.).color(INK)).fill(MINT).corner_radius(7);
                        if ui.add_sized([ui.available_width(),43.],go).clicked() {
                            if let Err(e)=self.start(){self.error=true; self.status=e.to_string();}
                        }
                    });
                    if self.launch.spawn!=IMPORT && !self.status.is_empty() {
                        ui.colored_label(if self.error {Color32::LIGHT_RED} else {MINT},&self.status);
                    }
                });
            });
        });
    }
}

struct Display {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    input: egui_winit::State,
    renderer: egui_wgpu::Renderer,
    art: egui::TextureHandle,
}

impl Display {
    fn new(el: &ActiveEventLoop) -> Result<Self> {
        let window = Arc::new(
            el.create_window(
                Window::default_attributes()
                    .with_title("MicroVoxel | Earth")
                    .with_inner_size(LogicalSize::new(656., 700.))
                    .with_min_inner_size(LogicalSize::new(520., 400.)),
            )?,
        );
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
        let surface = instance.create_surface(window.clone())?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            compatible_surface: Some(&surface),
            ..Default::default()
        }))
        .ok_or("No supported graphics adapter")?;
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default(), None))?;
        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .ok_or("No display format")?;
        if let Some(fmt) = surface
            .get_capabilities(&adapter)
            .formats
            .into_iter()
            .find(|f| !f.is_srgb())
        {
            config.format = fmt;
        }
        surface.configure(&device, &config);
        let ctx = egui::Context::default();
        ctx.set_visuals(egui::Visuals::dark());
        let art = artwork(&ctx)?;
        let input = egui_winit::State::new(
            ctx,
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            window.theme(),
            None,
        );
        let renderer = egui_wgpu::Renderer::new(&device, config.format, None, 1, false);
        Ok(Self {
            window,
            surface,
            device,
            queue,
            config,
            input,
            renderer,
            art,
        })
    }
    fn draw(&mut self, menu: &mut Menu) -> Result<()> {
        let size = self.window.inner_size();
        if size.width == 0 || size.height == 0 {
            return Ok(());
        }
        if (self.config.width, self.config.height) != (size.width, size.height) {
            self.config.width = size.width;
            self.config.height = size.height;
            self.surface.configure(&self.device, &self.config);
        }
        let frame = match self.surface.get_current_texture() {
            Ok(f) => f,
            Err(wgpu::SurfaceError::Timeout) => return Ok(()),
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                self.surface.configure(&self.device, &self.config);
                self.window.request_redraw();
                return Ok(());
            }
            Err(e) => return Err(e.into()),
        };
        let ctx = self.input.egui_ctx().clone();
        let result = ctx.run(self.input.take_egui_input(&self.window), |ctx| {
            menu.show(ctx, &self.art)
        });
        self.input
            .handle_platform_output(&self.window, result.platform_output);
        for (id, delta) in result.textures_delta.set {
            self.renderer
                .update_texture(&self.device, &self.queue, id, &delta);
        }
        let jobs = ctx.tessellate(result.shapes, result.pixels_per_point);
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [size.width, size.height],
            pixels_per_point: result.pixels_per_point,
        };
        let view = frame.texture.create_view(&Default::default());
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let extra =
            self.renderer
                .update_buffers(&self.device, &self.queue, &mut encoder, &jobs, &screen);
        let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        self.renderer
            .render(&mut pass.forget_lifetime(), &jobs, &screen);
        self.queue
            .submit(extra.into_iter().chain([encoder.finish()]));
        frame.present();
        for id in result.textures_delta.free {
            self.renderer.free_texture(&id);
        }
        if ctx.has_requested_repaint() {
            self.window.request_redraw();
        }
        Ok(())
    }
}

#[derive(Default)]
struct App {
    display: Option<Display>,
    menu: Menu,
    error: Option<String>,
    next: Option<Instant>,
}
impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.display.is_none() {
            match Display::new(el) {
                Ok(d) => {
                    d.window.request_redraw();
                    self.display = Some(d)
                }
                Err(e) => {
                    self.error = Some(e.to_string());
                    el.exit();
                }
            }
        }
    }
    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(d) = self.display.as_mut() else {
            return;
        };
        let response = d.input.on_window_event(&d.window, &event);
        if response.repaint {
            d.window.request_redraw();
        }
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::DroppedFile(path) if self.menu.child.is_none() => {
                self.menu.drop_model(path);
                d.window.request_redraw();
            }
            WindowEvent::RedrawRequested => {
                if let Err(e) = d.draw(&mut self.menu) {
                    self.error = Some(e.to_string());
                    el.exit();
                }
            }
            _ => {}
        }
    }
    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let now = Instant::now();
        if self.next.is_none_or(|next| now >= next) {
            if self.menu.child.is_some() {
                self.menu.poll();
                if self.menu.child.is_none() {
                    if let Some(d) = &self.display {
                        d.window.request_redraw();
                    }
                }
            }
            let previewing = self.menu.previewing();
            if previewing {
                if let Some(d) = &self.display {
                    d.window.request_redraw();
                }
            }
            self.next = Some(now + Duration::from_millis(if previewing { 33 } else { 350 }));
        }
        el.set_control_flow(ControlFlow::WaitUntil(self.next.unwrap()));
    }
}

pub(super) fn run() -> Result<()> {
    let event_loop = EventLoop::new()?;
    let mut app = App::default();
    // Open a design directly from a local development command. The menu
    // still requires Go or Export, even with a valid initial design.
    if let Ok(prompt) = std::env::var("FRONTIER_DESIGN_PROMPT") {
        let menu = &mut app.menu;
        menu.launch.spawn = IMPORT;
        menu.editor.prompt = prompt;
        if let Err(err) = menu.apply_pending() {
            menu.error = true;
            menu.status = err.to_string();
        }
    }
    event_loop.run_app(&mut app)?;
    if let Some(error) = app.error {
        return Err(error.into());
    }
    Ok(())
}

// Also runs in the packaged executables on build hosts without a desktop.
pub(super) fn check() -> Result<()> {
    if std::env::var_os("FRONTIER_VERIFY_RUNWAYS").is_some() {
        crate::aircraft::check_runways()?;
    }
    let ctx = egui::Context::default();
    let art = artwork(&ctx)?;
    let mut menu = Menu::default();
    menu.launch.strength = "250".into();
    for spawn in (0..IMPORT).chain([LOOKOUT, HANGAR]) {
        menu.launch.spawn = spawn;
        let frame = ctx.run(egui::RawInput::default(), |ctx| menu.show(ctx, &art));
        if frame.shapes.is_empty() {
            return Err("Empty launcher frame".into());
        }
        for tool in 0..3 {
            for seat in 0..3 {
                for plane in 0..4 {
                    let f = Launch {
                        tool,
                        seat,
                        plane,
                        ..menu.launch.clone()
                    };
                    let cmd = f.game(4294967295)?;
                    let args = cmd.get_args().map(|s| s.to_string_lossy().into_owned());
                    let parsed =
                        crate::options::parse_args(frontier_world::voxel_grid_args(args)?)?
                            .ok_or("Launch cancelled")?;
                    let value = |key: &str| cmd.get_envs().find(|(k, _)| *k == key)
                        .and_then(|(_, v)| v).and_then(|s| s.to_str());
                    let flag = |key: &str| value(key) == Some("1");
                    if parsed.seed != f.habitat().map_or(u32::MAX, |(seed, ..)| seed) as u64
                        || value("FRONTIER_FOX") != match spawn {
                            2 => Some("1"), 7 => Some("16"), _ => None,
                        }
                        || flag("FRONTIER_CONURE") != matches!(spawn, 2 | 6 | 7 | 8 | 10 | 13)
                        || flag("FRONTIER_EXPEDITION") != (spawn == EXPEDITION)
                        || flag("FRONTIER_ECOLOGY") != (10..=14).contains(&spawn)
                        || flag("FRONTIER_KOI") != matches!(spawn, 3 | 9 | 14)
                        || flag("FRONTIER_KINGFISHER") != (spawn == 8)
                        || flag("FRONTIER_TROUT") != (spawn == 9)
                        || flag("FRONTIER_BURROW") != (spawn == 5)
                        || value("FRONTIER_WALKERS") != match spawn {
                            4 => Some("custom"),
                            5 => Some("meerkat"),
                            6 => Some("meerkat,fox,humanoid,deer,spider"),
                            10 | 11 => Some("deer,deer,deer,deer,deer,deer"),
                            12 => Some("fox,meerkat,meerkat,meerkat,meerkat"),
                            _ => None,
                        }
                        || parsed.flight_parked != (spawn == 1)
                        || parsed.flight_walkup != (spawn == 1 && seat == 0)
                        || value("FRONTIER_EARTH_DEMOLITION") != match spawn {
                            LOOKOUT => Some("1"), HANGAR => Some("hangar"), _ => None,
                        }
                        || flag("FRONTIER_EARTH_BOMBS") != (tool == 2 || spawn >= LOOKOUT)
                        || parsed.red_pickaxe != (tool == 1 && spawn < LOOKOUT)
                        || !parsed.visual.native_lattice
                        || !parsed.rolling_terrain
                        || parsed.player_edit
                        || (spawn == 1
                            && parsed.flight_aircraft.name()
                                != ["DA62", "Turboprop Scout", "Skyhawk", "SR-71 Blackbird"][plane])
                    {
                        return Err("Launcher options did not round trip".into());
                    }
                }
            }
        }
    }
    // Exercise Go with a pending edit, using only embedded template data.
    // No files, native graphics adapter or child process are needed here.
    let seed = 3_907_124_685u32;
    menu.launch.spawn = IMPORT;
    menu.launch.seed = seed.to_string();
    menu.editor.prompt = "teal newt group 5 name Lagoon".into();
    let (resolved, cmd) = menu.prepare()?;
    let frame = ctx.run(egui::RawInput::default(), |ctx| menu.show(ctx, &art));
    let preview_uploaded = frame.textures_delta.set.iter().any(|(id, _)|
        *id != egui::TextureId::default() && *id != art.id());
    if !menu.previewing() || !preview_uploaded || frame.shapes.is_empty() {
        return Err("Creature designer preview did not initialize".into());
    }
    let model = menu.launch.imported.as_ref().ok_or("Missing designer model")?;
    let args = cmd.get_args().map(|s| s.to_string_lossy().into_owned());
    let parsed = crate::options::parse_args(frontier_world::voxel_grid_args(args)?)?
        .ok_or("Creature launch cancelled")?;
    let value = |key: &str| cmd.get_envs().find(|(k, _)| *k == key)
        .and_then(|(_, v)| v).and_then(|s| s.to_str());
    if resolved != seed || parsed.seed != u64::from(seed)
        || model.name != "Lagoon" || model.wildlife.map(|w| w.group) != Some(5)
        || value("FRONTIER_DESKTOP_CREATURE") != Some(model.source.as_str())
        || value("FRONTIER_DESKTOP") != Some("1")
        || value("FRONTIER_EXPEDITION") != Some("1")
        || value("FRONTIER_EXPEDITION_SAVE") != Some("1")
        || value("FRONTIER_WALKERS").is_some()
    {
        return Err("Creature designer did not launch a seeded, autosaving expedition".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_launcher_options() {
        check().unwrap();
        let mut launch = Launch::default();
        launch.seed = "4294967296".into();
        assert!(launch.validate().is_err());
        launch.seed = "0".into();
        launch.strength = "0".into();
        assert!(launch.validate().is_err());
    }
    #[test]
    fn desktop_launcher_options_failed_drop_cannot_run_a_stale_model() {
        let examples = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../creatures/examples");
        let mut menu = Menu::default();
        menu.drop_model(examples.join("beetle.json"));
        assert!(!menu.error);
        assert_eq!(menu.launch.preset(), 4);
        menu.drop_model(examples.join("missing.json"));
        assert!(menu.error && menu.launch.game(0).is_err());
        menu.drop_model(examples.join("trout.json"));
        assert!(!menu.error);
        assert_eq!(menu.launch.preset(), 9);
        assert!(menu.launch.game(0).is_ok());
    }
    #[test]
    fn desktop_launcher_options_for_imported_models() {
        use frontier_creatures::blueprint::{BEETLE, KINGFISHER, TROUT};
        assert!(Import::parse("{}".to_owned()).is_err());
        for (text, seed, key) in [
            (BEETLE, 1270969192, "FRONTIER_WALKERS"),
            (KINGFISHER, 3744885251, "FRONTIER_CONURE"),
            (TROUT, 44, "FRONTIER_KOI"),
        ] {
            let mut launch = Launch { spawn: IMPORT, ..Default::default() };
            assert!(launch.validate().is_err());
            launch.imported = Some(Import::parse(text.to_owned()).unwrap());
            assert_eq!(launch.habitat().unwrap().0, seed);
            let cmd = launch.game(0).unwrap();
            assert!(cmd.get_envs().any(|(k,v)| k == key && v.is_some()));
            let has_model = |c: &Command| c.get_envs().any(|(k,v)|
                k == "FRONTIER_DESKTOP_CREATURE" && v == Some(std::ffi::OsStr::new(text)));
            assert!(has_model(&cmd));
            launch.spawn = 2;
            assert!(!has_model(&launch.game(0).unwrap()));
        }
    }
}

// Use the exact same process builder as Go when checking native screenshots.
pub(super) fn capture(dir: PathBuf) -> Result<()> {
    check()?;
    // Survey from outside the parked plane to keep the cockpit out of view.
    for (name, spawn, seat, seed) in [
        ("wilderness", 0, 0, 44),
        ("lookout", LOOKOUT, 0, 44),
        ("hangar", HANGAR, 0, 44),
        ("walkup", 1, 0, 44),
        ("pilot", 1, 1, 44),
        ("runway", 1, 0, 44),
        ("runway8", 1, 0, 8),
        ("runway12345", 1, 0, 12345),
    ] {
        let menu = Launch {
            spawn,
            seat,
            ..Default::default()
        };
        let png = dir.join(format!("{name}.png"));
        let mut cmd = menu.game(seed)?;
        if name.starts_with("runway") {
            cmd.env("FRONTIER_DESKTOP_SURVEY", "1");
        }
        // The headless survey omits dynamic bodies and tools. Use the
        // actual interactive renderer for the two construction starts.
        let status = if menu.demolition().is_some() {
            cmd.args(["--frames", "8", "--warmup", "0", "--capture-on-exit"])
                .arg(&png).status()?
        } else {
            cmd.arg("--capture").arg(&png).status()?
        };
        if !status.success() || !png.is_file() {
            return Err(format!("Desktop {name} capture failed").into());
        }
    }
    Ok(())
}
