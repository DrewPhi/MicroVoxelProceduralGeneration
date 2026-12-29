//! Range controls own F5/F9 even after boarding or restoring a save.
//! The hangar has no joint checkpoint for terrain, panels and aircraft.

use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Range {
    Hangar,
    Lookout,
}

fn current() -> Option<Range> {
    static RANGE: std::sync::OnceLock<Option<Range>> = std::sync::OnceLock::new();
    *RANGE.get_or_init(|| match std::env::var("FRONTIER_EARTH_DEMOLITION").as_deref() {
        Ok("hangar") => Some(Range::Hangar),
        Ok("1") => Some(Range::Lookout),
        _ => None,
    })
}

pub(crate) fn requested() -> bool {
    current().is_some()
}

pub(crate) fn hangar_requested() -> bool {
    current() == Some(Range::Hangar)
}

impl Range {
    fn checkpoint(
        self,
        flying: bool,
        restore: bool,
        run: impl FnOnce(bool) -> crate::Result<()>,
    ) -> &'static str {
        if self == Self::Hangar {
            return "Hangar starts fresh · Use Insert in stamp mode to save a blueprint";
        }
        if flying {
            return "Exit the aircraft to save or restore the lookout";
        }
        match run(restore) {
            Ok(()) if restore => "Lookout restored",
            Ok(()) => "Lookout saved · F9 restores this seed",
            Err(error) => {
                eprintln!("Lookout checkpoint failed: {error}");
                if restore {
                    "F9 failed · Check the seed and whether you saved with F5"
                } else {
                    "F5 failed · See the terminal for details"
                }
            }
        }
    }
}

impl crate::Viewer {
    pub(crate) fn range_checkpoint(&mut self, restore: bool) {
        let Some(range) = current() else { return };
        let Some(mining) = &mut self.game.mining else {
            return;
        };
        mining.save_notice = None;
        let message = range.checkpoint(self.game.aircraft.is_some(), restore, |load| {
            self.mine_checkpoint(load)
        });
        // F9 can replace the entire session. Preserve more specific notices
        // from the actual save, such as an armed charge or an unfinished cut.
        if let Some(mining) = &mut self.game.mining {
            mining
                .save_notice
                .get_or_insert_with(|| (Instant::now(), message));
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct RangeInfo {
    range: Range,
    seed: u64,
    active: bool,
    copied: bool,
    building: bool,
}

impl RangeInfo {
    pub(in crate::mining) fn new(mining: &Mining, world: &World, active: bool) -> Option<Self> {
        Some(Self {
            range: current()?,
            seed: world.seed(),
            active,
            copied: mining.has_blueprint(),
            building: !matches!(mining.build, crate::mining::construction::Build::Off),
        })
    }

    pub(crate) fn hud(self, ui: &mut egui::Ui, flying: bool) {
        if flying {
            ui.label(match self.range {
                Range::Hangar => "Hangar · No flight or world saves",
                Range::Lookout => "Exit aircraft for F5 / F9",
            });
            return;
        }
        if !self.active {
            ui.label("Click to capture the mouse");
            return;
        }
        match self.range {
            Range::Hangar => ui.label("Hangar · Fresh start each launch"),
            Range::Lookout => ui.label(format!("Seed {} · F5 save · F9 restore", self.seed)),
        };
        if self.building {
            return;
        }
        ui.small(if self.copied {
            "0 build · C recall blueprint"
        } else {
            "0 build · K set corners · C copy"
        });
    }

    pub(crate) fn settings(self, ui: &mut egui::Ui, flying: bool) {
        match self.range {
            Range::Hangar => {
                ui.heading(format!("Hangar · Seed {}", self.seed));
                ui.label("Each launch starts fresh. F5 and F9 are disabled here, including in the aircraft.");
                ui.label("Resume play to fire the 125× roof charge with F4.");
            }
            Range::Lookout => {
                ui.heading(format!("Lookout · Seed {}", self.seed));
                ui.label("Resume play to fire the base charge with F4. Outside the aircraft, F5 saves and F9 restores.");
                ui.small("To resume later, launch the same seed and press F9.");
                ui.monospace(format!(
                    "./tools/play_earth.sh demolition {} --seed {}",
                    bomb::strength(),
                    self.seed
                ));
            }
        }
        if flying {
            ui.label("Exit the aircraft to use building and demolition controls.");
        }
        ui.small("G throws a bomb. Press G again to detonate early. Wait for it to finish before using F4.");
        ui.small("0 opens build mode. K sets each corner. C recalls a copy or starts a new selection.");
        ui.small("The clipboard lasts until you quit the game. Insert saves a stamp to an empty slot. End cycles slots and Home loads.");
        ui.separator();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlands_camera_range_checkpoints_do_not_write_flight_or_hangar_slots() {
        for restore in [false, true] {
            for flying in [false, true] {
                assert!(Range::Hangar
                    .checkpoint(flying, restore, |_| panic!("unauthorized file access"))
                    .contains("fresh"));
            }
            assert!(Range::Lookout
                .checkpoint(true, restore, |_| panic!("unexpected cockpit save"))
                .contains("Exit"));
            let mut called = None;
            let message = Range::Lookout.checkpoint(false, restore, |load| {
                called = Some(load);
                Ok(())
            });
            assert_eq!(called, Some(restore));
            assert!(message.contains(if restore { "restored" } else { "saved" }));
            let failed = Range::Lookout.checkpoint(false, restore, |_| Err("missing slot".into()));
            assert!(failed.contains("failed"));
        }
    }
}
