//! Native launcher. Start a fresh process for each world because generator,
//! voxel grid and GPU options are set once at engine startup.
use crate::Result;
use egui::{vec2, Color32, RichText};
use std::{
    hash::{BuildHasher, RandomState},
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

fn roll() -> u32 {
    // The standard library obtains random keys on all three desktop platforms.
    RandomState::new().hash_one("MicroVoxel Earth") as u32
}

#[derive(Clone)]
struct Launch {
    seed: String,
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
    // The wildlife studies use surveyed locations. Remember any previous
    // wilderness or runway seed while browsing the two fixed starting views.
    fn habitat(&self) -> Option<(u32, &'static str, &'static str)> {
        match self.spawn {
            2 => Some((1270969192, "-10531.1308,122.8,-10001.26379", "-10461.1308,101.8,-9931.26379")),
            3 => Some((44, "-12976,-0.56,45056", "-12976,-0.66,45059.2")),
            _ => None,
        }
    }
    fn validate(&self) -> Result<()> {
        if self.habitat().is_none() && !self.seed.trim().is_empty() {
            self.seed
                .trim()
                .parse::<u32>()
                .map_err(|_| "Enter a seed from 0 to 4294967295, or clear it for a random seed.")?;
        }
        if self.tool == 2 {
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
            if self.spawn == 2 {
                cmd.env("FRONTIER_FOX", "1").env("FRONTIER_CONURE", "1")
                    .args(["--sun-azimuth", "298", "--sun-elevation", "24"]);
            } else {
                cmd.env("FRONTIER_KOI", "1")
                    .args(["--sun-azimuth", "205", "--sun-elevation", "38"]);
            }
        } else {
            cmd.env("FRONTIER_HIGHLANDS_EXPLORE", "random")
                .args(["--walk", "off", "--sun-azimuth", "298", "--sun-elevation", "24"]);
        }
        match self.tool {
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
    child: Option<Child>,
    status: String,
    error: bool,
    log: PathBuf,
}
impl Menu {
    fn start(&mut self) -> Result<()> {
        self.launch.validate()?;
        let seed = if let Some((seed, ..)) = self.launch.habitat() {
            seed
        } else if self.launch.seed.trim().is_empty() {
            roll()
        } else {
            self.launch.seed.trim().parse()?
        };
        let mut cmd = self.launch.game(seed)?;
        let root = ["LOCALAPPDATA", "XDG_CACHE_HOME", "HOME", "USERPROFILE"]
            .iter()
            .find_map(std::env::var_os)
            .map(PathBuf::from)
            .ok_or("No writable user folder found")?;
        let dir = root.join(".microvoxel");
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
                let fraction=area.height()/width*16./9.;
                let uv=egui::Rect::from_min_size(egui::pos2(0.,0.48-fraction*0.5),egui::vec2(1.,fraction));
                let p=ui.painter();
                p.image(art.id(),area,uv,Color32::from_gray(205));
                let text=area.left_bottom()+vec2(26.,-21.);
                p.text(text,egui::Align2::LEFT_BOTTOM,"MicroVoxel",egui::FontId::proportional(40.),Color32::WHITE);
                p.text(text-vec2(0.,51.),egui::Align2::LEFT_BOTTOM,"EARTH    /    6.8 PREVIEW",egui::FontId::monospace(13.),MINT);
                egui::Frame::new().inner_margin(24).show(ui,|ui|{
                    ui.spacing_mut().item_spacing=vec2(8.,10.);
                    ui.spacing_mut().interact_size.y=32.;
                    ui.add_enabled_ui(self.child.is_none(),|ui|{
                        let f=&mut self.launch;
                        row(ui,"Spawn",|ui|choices(ui,&mut f.spawn,&["Wilderness","Runway","Fox + bird","Koi"]));
                        row(ui,"World seed",|ui|{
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
                        row(ui,"Tool",|ui|choices(ui,&mut f.tool,&["Bare hands","Pickaxe + saw","Bomb"]));
                        if f.tool==2 {
                            row(ui,"Strength",|ui|{
                                ui.horizontal(|ui|{
                                    ui.add_sized([102.,32.],egui::TextEdit::singleline(&mut f.strength).font(egui::TextStyle::Monospace));
                                    ui.label("× blast volume");
                                });
                            });
                        }
                        row(ui,"Resolution",|ui|choices(ui,&mut f.size,&["960 × 540","1280 × 720","1920 × 1080"]));
                        ui.add_space(4.);
                        let hints = if f.spawn==1 && f.seat!=0 {"Shift / Ctrl   throttle     ·     W / S   pitch     ·     C   camera"}
                            else if f.tool==2 {"G   throw     ·     G again   detonate     ·     F   walk or fly"}
                            else if f.tool==1 {"Click   swing     ·     Z / X   cut     ·     F   walk or fly"}
                            else {"Click   capture mouse     ·     WASD   move     ·     F   walk or fly"};
                        ui.label(RichText::new(hints).color(MINT).size(14.));
                        if f.spawn==1 {ui.label("V   board or leave a parked plane. Tools work outside.");}
                        ui.label(if f.habitat().is_some() {"F5   save world and animals     ·     F9   restore     ·     No autosave"}
                            else {"Each session starts fresh. Use F5 to save and F9 to restore."});
                        let go=egui::Button::new(RichText::new("Go").strong().size(19.).color(INK)).fill(MINT).corner_radius(7);
                        if ui.add_sized([ui.available_width(),43.],go).clicked() {
                            if let Err(e)=self.start(){self.error=true; self.status=e.to_string();}
                        }
                    });
                    if !self.status.is_empty() {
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
            self.next = Some(now + Duration::from_millis(350));
        }
        el.set_control_flow(ControlFlow::WaitUntil(self.next.unwrap()));
    }
}

pub(super) fn run() -> Result<()> {
    let event_loop = EventLoop::new()?;
    let mut app = App::default();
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
    for spawn in 0..=3 {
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
                    let flag = |key: &str| cmd.get_envs().any(|(k, v)| k == key && v == Some(std::ffi::OsStr::new("1")));
                    if parsed.seed != f.habitat().map_or(u32::MAX, |(seed, ..)| seed) as u64
                        || flag("FRONTIER_FOX") != (spawn == 2)
                        || flag("FRONTIER_CONURE") != (spawn == 2)
                        || flag("FRONTIER_KOI") != (spawn == 3)
                        || parsed.flight_parked != (spawn == 1)
                        || parsed.flight_walkup != (spawn == 1 && seat == 0)
                        || parsed.red_pickaxe != (tool == 1)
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
}

// Use the exact same process builder as Go when checking native screenshots.
pub(super) fn capture(dir: PathBuf) -> Result<()> {
    check()?;
    // Survey from outside the parked plane to keep the cockpit out of view.
    for (name, spawn, seat, seed) in [
        ("wilderness", 0, 0, 44),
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
        let status = cmd.arg("--capture").arg(&png).status()?;
        if !status.success() || !png.is_file() {
            return Err(format!("Desktop {name} capture failed").into());
        }
    }
    Ok(())
}
