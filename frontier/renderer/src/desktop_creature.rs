//! A small text editor for desktop wildlife. Each successful edit becomes
//! the next source, the launch payload, and the exact bytes exported.
use super::{roll, user_dir, Controller, Import, Launch, IMPORT, MINT};
use crate::Result;
use std::{io::Write, path::PathBuf};

#[path = "desktop_creature_preview.rs"]
mod preview;
#[path = "desktop_creature_prompt.rs"]
mod prompt;

#[derive(Default)]
pub(super) struct Editor {
    pub prompt: String,
    preview: Option<preview::Preview>,
}

fn export(model: &Import, target: PathBuf) -> Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target)?;
    if let Err(e) = file
        .write_all(model.source.as_bytes())
        .and_then(|_| file.sync_all())
    {
        drop(file);
        let _ = std::fs::remove_file(target);
        return Err(e.into());
    }
    Ok(())
}

impl Editor {
    pub fn install(&mut self, launch: &mut Launch, model: Import) -> Result<()> {
        let preview = preview::Preview::new(&model, model.key)?;
        launch.imported = Some(model);
        launch.spawn = IMPORT;
        self.preview = Some(preview);
        self.prompt.clear();
        Ok(())
    }

    pub fn apply(&mut self, launch: &mut Launch) -> Result<()> {
        let model = prompt::apply(&self.prompt, launch.imported.as_ref())?;
        self.install(launch, model)
    }

    pub fn animating(&self) -> bool {
        self.preview.as_ref().is_some_and(|v| !v.paused)
    }
    pub fn show_preview(&mut self, ui: &mut egui::Ui, rect: egui::Rect, active: bool) -> bool {
        if let Some(preview) = &mut self.preview {
            preview.show(ui, rect, active);
            true
        } else {
            false
        }
    }

    pub fn controls(
        &mut self,
        ui: &mut egui::Ui,
        launch: &mut Launch,
        status: &mut String,
        error: &mut bool,
    ) {
        let apply = ui
            .horizontal(|ui| {
                let width = (ui.available_width() - 96.).max(100.);
                let hint = if launch.imported.is_some() {
                    "Edit, e.g. wider, purple, name Iris"
                } else {
                    "gold beetle herd of 4 grass grazer"
                };
                let entry = ui.add_sized(
                    [width, 32.],
                    egui::TextEdit::singleline(&mut self.prompt)
                        .hint_text(hint)
                        .char_limit(512),
                );
                if entry.changed() && *error {
                    status.clear();
                    *error = false;
                }
                let enter = entry.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                ui.add_sized([86., 32.], egui::Button::new("Apply"))
                    .clicked()
                    || enter
            })
            .inner;
        if apply {
            let result = self.apply(launch);
            *error = result.is_err();
            *status = result.err().map(|e| e.to_string()).unwrap_or_default();
            ui.ctx().request_repaint();
        }
        ui.collapsing("Examples   ·   local commands or drop a creature JSON",|ui| {
            ui.label("Choose a starting body or drop a file. Repeating a template resets edits.");
            for example in [
                "gold beetle 8 legs grass grazer herd of 4 nest breed",
                "green newt land group 3",
                "red adder hunter sand pack of 3",
                "blue kingfisher flock of 5",
                "teal trout school of 6",
            ] {
                if ui.selectable_label(false,example).clicked() {self.prompt=example.into();}
            }
            ui.label("Try wider, slimmer, longer, taller, purple, #2462af or paint shell red. Put name Iris last.");
            ui.label("Use density, stride, lift or swing followed by a number. Stride and lift use voxels. Swing uses seconds.");
            ui.label("Newts start as 3 breeding grazers. Other templates start solo. Add wild for a group of 4, group 1 through group 8 for a population or solo for a fixed demo.");
            ui.label("Walkers support land, grass, sand, snow, grazer, hunter, forage, breed and no breeding. Only legged animals build nests or burrows.");
            if let Some(model)=&launch.imported {
                if let Ok(value)=serde_json::from_str::<serde_json::Value>(&model.source) {
                    if let Some(colors)=value["palette"].as_object() {
                        ui.label(format!("Paint   {}",colors.keys().map(String::as_str).collect::<Vec<_>>().join("  ·  ")));
                    }
                }
            }
        });
        if let (Some(v), Some(model)) = (&mut self.preview, &launch.imported) {
            let actions = ui
                .horizontal_wrapped(|ui| -> Result<()> {
                    if ui.button(if v.paused { "Play" } else { "Pause" }).clicked() {
                        v.paused = !v.paused;
                    }
                    if ui.button("Push").clicked() {
                        v.nudge();
                    }
                    if ui
                        .button("Vary")
                        .on_hover_text("Preview a different individual")
                        .clicked()
                    {
                        *v = preview::Preview::new(model, roll())?;
                    }
                    if ui
                        .add_enabled(
                            self.prompt.trim().is_empty(),
                            egui::Button::new("Export JSON"),
                        )
                        .clicked()
                    {
                        let dir = user_dir()?.join("creatures");
                        std::fs::create_dir_all(&dir)?;
                        let target = dir.join(format!("creature-{:08x}.json", roll()));
                        export(model, target.clone())?;
                        *error = false;
                        *status = format!("Saved {}", target.display());
                    }
                    if v.key != model.key {
                        ui.weak("Variant preview");
                    }
                    Ok(())
                })
                .inner;
            if let Err(e) = actions {
                *error = true;
                *status = e.to_string();
            }
            if let Some(w) = model.wildlife {
                let breed = if w.breed { "  ·  Breeding" } else { "" };
                let diet = match w.diet {
                    frontier_creatures::blueprint::Diet::Prey => "Hunter",
                    frontier_creatures::blueprint::Diet::Plants => "Grazer",
                    frontier_creatures::blueprint::Diet::Forage => "Forager",
                };
                let den = match w.den {
                    frontier_creatures::blueprint::Den::Nest => "  ·  Nest",
                    frontier_creatures::blueprint::Den::Burrow => "  ·  Burrow",
                    frontier_creatures::blueprint::Den::None => "",
                };
                ui.colored_label(
                    MINT,
                    format!(
                        "Wild  ·  {:?}  ·  Group {}  ·  {diet}{den}{breed}",
                        w.habitat, w.group
                    ),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{artwork, Menu, EXPEDITION};
    use super::*;
    use frontier_creatures::blueprint::{Den, Diet, Habitat};
    use std::ffi::OsStr;
    #[test]
    fn desktop_launcher_options_custom_wildlife() {
        let mut m = Menu::default();
        m.launch.spawn = IMPORT;
        m.editor.prompt = "gold beetle 8 legs grass grazer herd of 4 nest breed name Amber".into();
        m.apply_pending().unwrap();
        assert!(m.previewing());
        assert_eq!(m.launch.preset(), EXPEDITION);
        assert!(m.launch.habitat().is_none());
        let species = m.launch.imported.as_ref().unwrap();
        assert_eq!(species.name, "Amber");
        let wild = species.wildlife.unwrap();
        assert_eq!(
            (wild.habitat, wild.group, wild.diet, wild.den, wild.breed),
            (Habitat::Grass, 4, Diet::Plants, Den::Nest, true)
        );
        let cmd = m.launch.game(989).unwrap();
        let var = |name: &str| {
            cmd.get_envs()
                .find_map(|(k, v)| if k == name { v } else { None })
        };
        assert_eq!(
            var("FRONTIER_DESKTOP_CREATURE"),
            Some(OsStr::new(&species.source))
        );
        assert_eq!(var("FRONTIER_EXPEDITION"), Some(OsStr::new("1")));
        assert_eq!(var("FRONTIER_EXPEDITION_SAVE"), Some(OsStr::new("1")));
        assert_eq!(var("FRONTIER_WALKERS"), None);
        assert!(cmd.get_args().any(|a| a == "989"));

        let before = species.source.clone();
        for bad in [
            "group 0",
            "group 9",
            "8 legz",
            "legs 3",
            "3 legs",
            "breed group 1",
            "water",
            "lift 9999",
            "paint nope red",
        ] {
            m.editor.prompt = bad.into();
            assert!(m.apply_pending().is_err(), "{bad}");
            assert_eq!(m.editor.prompt, bad);
            assert_eq!(m.launch.imported.as_ref().unwrap().source, before);
        }
        m.editor.prompt = "solo paint shell #4815ee".into();
        m.apply_pending().unwrap();
        assert_eq!(m.launch.preset(), 4);
        let json = &m.launch.imported.as_ref().unwrap().source;
        let obj: serde_json::Value = serde_json::from_str(json).unwrap();
        assert!(obj.get("wildlife").is_none());
        assert_eq!(obj["palette"]["shell"][0], "#4815ee");
        assert_eq!(obj["legs"].as_array().unwrap().len(), 4);
        assert_eq!(obj["name"], "Amber");
        let ctx = egui::Context::default();
        let art = artwork(&ctx).unwrap();
        let result = ctx.run(egui::RawInput::default(), |ctx| m.show(ctx, &art));
        assert!(!result.shapes.is_empty());
    }

    #[test]
    fn desktop_launcher_options_template_population_defaults_and_solo() {
        let newt = prompt::apply("newt", None).unwrap();
        assert_eq!(newt.source, frontier_creatures::blueprint::NEWT);
        let w = newt.wildlife.unwrap();
        assert_eq!(
            (w.habitat, w.group, w.diet, w.breed),
            (Habitat::Land, 3, Diet::Plants, true)
        );
        let edited = prompt::apply("green", Some(&newt)).unwrap();
        assert_eq!(edited.wildlife, Some(w));
        assert!(prompt::apply("group 1", Some(&edited)).is_err());
        let single = prompt::apply("group 1 no breeding", Some(&edited)).unwrap();
        assert_eq!(single.wildlife.unwrap().group, 1);
        assert!(prompt::apply("newt solo", None).unwrap().wildlife.is_none());
        assert!(prompt::apply("solo", Some(&newt))
            .unwrap()
            .wildlife
            .is_none());
    }

    #[test]
    fn desktop_launcher_options_species_export_roundtrip() {
        let species = prompt::apply("blue kingfisher flock of 5", None).unwrap();
        let path =
            std::env::temp_dir().join(format!("test-{}-{}.json", std::process::id(), roll()));
        export(&species, path.clone()).unwrap();
        let fish = prompt::apply("teal trout school of 6", None).unwrap();
        assert!(export(&fish, path.clone()).is_err());
        let value = Import::open(path.clone()).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(value.source, species.source);
        assert_eq!(value.wildlife.unwrap().habitat, Habitat::Air);
        assert_eq!(fish.wildlife.unwrap().habitat, Habitat::Water);
        assert!(prompt::apply("nest", Some(&fish)).is_err());
        assert!(prompt::apply("grazer", Some(&species)).is_err());
        assert!(prompt::apply("red", None).is_err());
    }
}
