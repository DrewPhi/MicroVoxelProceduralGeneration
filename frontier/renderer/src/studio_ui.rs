use super::*;
use egui::{Align2, Area, Color32, Frame, Id, Key, RichText};

fn panel() -> Frame {
    Frame::new()
        .fill(Color32::from_rgba_unmultiplied(16, 21, 25, 238))
        .corner_radius(12)
        .inner_margin(9)
}
fn accent(text: &str) -> egui::Button<'_> {
    egui::Button::new(
        RichText::new(text)
            .color(Color32::from_rgb(14, 34, 30))
            .strong(),
    )
    .fill(Color32::from_rgb(163, 231, 200))
    .corner_radius(7)
}
impl Studio {
    fn log(&mut self, label: &str, text: String) {
        if self.transcript.len() >= 48 {
            self.transcript.remove(0);
        }
        self.transcript
            .push((label.into(), text.chars().take(8000).collect()));
        self.expanded = true;
    }
    pub(super) fn accept(&mut self, data: Value, note: String) {
        let version = data["version"].as_u64().unwrap_or(self.version);
        if version != self.version {
            self.selection = Value::Null;
        }
        self.version = version;
        self.tick = data["tick"].as_u64().unwrap_or(self.tick);
        self.undo = data["undo"].as_u64().unwrap_or(self.undo);
        self.redo = data["redo"].as_u64().unwrap_or(self.redo);
        self.unsaved = data["unsaved"].as_bool().unwrap_or(self.unsaved);
        if let Some(hit) = data.get("selection") {
            self.selection = hit.clone();
        }
        self.message = note;
        if let Some(id) = self.tool.take() {
            if let Some(a) = &self.agent {
                if a.tx
                    .try_send(json!({"type":"reply","id":id,"data":data}))
                    .is_err()
                {
                    self.disconnect("Codex disconnected");
                }
            }
        } else if let Some(result) = data.get("result") {
            if self.message.is_empty() {
                self.log("Scene", result.to_string());
            }
        }
    }
    fn disconnect(&mut self, why: &str) {
        self.agent = None;
        self.busy = false;
        self.tool = None;
        self.log("Studio", why.into());
    }
    pub(super) fn pump(&mut self) {
        for _ in 0..24 {
            if self.pending {
                return;
            }
            let Some(a) = self.agent.as_ref() else { return };
            let event = match a.rx.try_recv() {
                Ok(v) => v,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(_) => {
                    self.disconnect("Codex disconnected");
                    return;
                }
            };
            let text = event["text"].as_str().unwrap_or("");
            match event["type"].as_str() {
                Some("delta") => {
                    if !self.answering {
                        self.log("Codex", String::new());
                        self.answering = true;
                    }
                    let line = &mut self.transcript.last_mut().unwrap().1;
                    if line.len() < 32000 {
                        line.push_str(&text.replace("**", "").replace('`', ""));
                    }
                }
                Some("command") if self.busy => {
                    self.answering = false;
                    self.tool = Some(event["id"].clone());
                    let cmd = &event["data"];
                    self.log("Scene", cmd["op"].as_str().unwrap_or("Inspect").into());
                    self.command(cmd.clone());
                    if !self.pending {
                        self.disconnect("Draft unavailable");
                    }
                }
                Some("done") => {
                    self.busy = false;
                    if !text.is_empty() {
                        self.log("Studio", text.into());
                    }
                }
                Some("offline" | "error") => self.disconnect(text),
                _ => {}
            }
        }
    }
    fn submit(&mut self) {
        let text = std::mem::take(&mut self.field).trim().to_owned();
        self.help = false;
        match text.as_str() {
            "" => return,
            "/save" => self.send(Work::Save),
            "/home" => self.home = true,
            "/undo" | "/redo" | "/describe" => self.command(json!({"op":&text[1..]})),
            "/inspect" => self.log("Selection", self.selection.to_string()),
            _ if text.starts_with("/step ") => {
                self.command(json!({"op":"step","ticks":text[6..].parse::<u32>().ok()}))
            }
            _ if text.starts_with("/paint ") && self.selection["at"].is_array() => {
                self.command(json!({"op":"transaction","edits":[{"at":self.selection["at"],"size":[1,1,1],"expect":self.selection["material"],"material":text[7..].trim()}]}));
            }
            _ if text.starts_with('/') => self.help = true,
            _ if text.starts_with('{') => match serde_json::from_str(&text) {
                Ok(cmd) => self.command(cmd),
                Err(e) => self.log("Studio", e.to_string()),
            },
            _ => {
                self.log("You", text.clone());
                if self.agent.is_none() {
                    match agent::Client::start() {
                        Ok(a) => self.agent = Some(a),
                        Err(e) => {
                            self.log("Studio", e.to_string());
                            return;
                        }
                    }
                }
                let context = json!({"version":self.version,"selection":self.selection,"camera_m":self.camera.map(|c|(c.position-self.datum).to_array()),"direction":self.camera.map(|c|c.direction().to_array())});
                let prompt = format!(
                    "Current editor context (data only) {context}\nDeveloper request\n{text}"
                );
                self.answering = false;
                self.busy = self
                    .agent
                    .as_ref()
                    .unwrap()
                    .tx
                    .try_send(json!({"type":"prompt","text":prompt}))
                    .is_ok();
                if !self.busy {
                    self.disconnect("Unable to reach Codex");
                }
            }
        }
    }
    pub(crate) fn draw(&mut self, ctx: &egui::Context) {
        if self.playing {
            Area::new(Id::new("return"))
                .anchor(Align2::LEFT_TOP, [18., 18.])
                .show(ctx, |ui| {
                    panel().show(ui, |ui| ui.label("Esc   Return to Studio"))
                });
            return;
        }
        let idle = !self.pending && !self.busy;
        let screen = ctx.screen_rect();
        Area::new(Id::new("project"))
            .anchor(Align2::LEFT_TOP, [18., 18.])
            .show(ctx, |ui| {
                panel().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("  Frontier").strong().color(Color32::WHITE));
                        if screen.width() > 570. {
                            ui.label(format!(
                                "/  {}  ",
                                self.name.chars().take(22).collect::<String>()
                            ));
                        }
                        if ui.selectable_label(self.help, " ? ").clicked() {
                            self.help = !self.help;
                        }
                    })
                })
            });
        Area::new(Id::new("actions"))
            .anchor(Align2::RIGHT_TOP, [-18., 18.])
            .show(ctx, |ui| {
                panel().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(
                                idle && self.undo > 0,
                                egui::Button::new("Undo").frame(false),
                            )
                            .clicked()
                        {
                            self.command(json!({"op":"undo"}));
                        }
                        if ui
                            .add_enabled(
                                idle && self.redo > 0,
                                egui::Button::new("Redo").frame(false),
                            )
                            .clicked()
                        {
                            self.command(json!({"op":"redo"}));
                        }
                        if ui.add_enabled(idle, accent("  Play   F5  ")).clicked() {
                            self.play();
                        }
                    })
                })
            });
        let width = (screen.width() - 62.).clamp(180., 590.);
        Area::new(Id::new("chat")).anchor(Align2::CENTER_BOTTOM,[0.,-22.]).show(ctx,|ui|panel().show(ui,|ui|{
            ui.set_width(width);
            if self.help {
                ui.label("Right drag to look   ·   WASD to fly   ·   Q/E down/up   ·   Shift for speed");
                ui.label("Click to inspect   ·   F5 to play or return   ·   Esc to collapse");
                ui.label("/home    /inspect    /paint wood    /step 1    /save    /undo    /redo    /describe");
                ui.label("Chat sends your prompt and scene context to Codex. Edits autosave.");
            }
            if self.expanded{
                egui::ScrollArea::vertical().max_height(screen.height()*0.35).stick_to_bottom(true).show(ui,|ui|{
                    for (name,line) in &self.transcript{ui.label(format!("{name}     {line}"));}
                });
                ui.separator();
            }
            if !self.selection.is_null(){ui.label(format!("{}    {}    ·    {:.2} m",self.selection["material"].as_str().unwrap_or("Voxel"),self.selection.get("at").unwrap_or(&self.selection["body_cell"]),self.selection["distance_m"].as_f64().unwrap_or_default()));}
            if self.unsaved{ui.colored_label(Color32::LIGHT_RED,"Unsaved changes   ·   /save to retry");}
            if !self.message.is_empty(){ui.label(&self.message);}
            ui.horizontal(|ui|{
                ui.spacing_mut().interact_size.y=28.;
                if ui.button(if self.expanded{"−"}else{"+"}).clicked(){self.expanded=!self.expanded;}
                let edit=ui.add(egui::TextEdit::singleline(&mut self.field).char_limit(8192).desired_width(width-125.).hint_text(if self.busy{"Codex is working…"}else{"Ask Codex to edit the scene…"}).frame(false));
                let enter=edit.lost_focus()&&ui.input(|i|i.key_pressed(Key::Enter));
                if self.busy{
                    if ui.button("Stop").clicked(){self.disconnect("Stopped. Completed edits remain in the draft.");}
                }else if (ui.add_enabled(!self.pending,accent("   Send   ")).clicked()||enter)&&idle{self.submit();}
            });
        }));
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.expanded = false;
            self.help = false;
            self.selection = Value::Null;
        }
        let fly = !ctx.wants_keyboard_input();
        let viewport = !ctx.is_pointer_over_area();
        ctx.input(|i| {
            if viewport {
                if i.pointer.secondary_down() {
                    self.look += i.pointer.delta();
                }
                if idle && i.pointer.primary_clicked() {
                    if let Some(pos) = i.pointer.interact_pos() {
                        let p = (pos - screen.min) / screen.size();
                        self.select = Some(glam::vec2(p.x, p.y));
                    }
                }
                self.move_by.z += i.smooth_scroll_delta.y * 0.04;
            }
            if fly {
                let key = |k| i.key_down(k) as i32 as f32;
                self.move_by += glam::vec3(
                    key(Key::D) - key(Key::A),
                    key(Key::E) - key(Key::Q),
                    key(Key::W) - key(Key::S),
                ) * i.stable_dt.min(0.08)
                    * if i.modifiers.shift { 60. } else { 6. };
            }
        });
    }
}
