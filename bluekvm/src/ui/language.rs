//! Keep the current flag and the endonym visible in any interface language.
use super::Command;
use crate::i18n::{LANGUAGES, Language, current, tr};
use egui::{ColorImage, Id, TextureHandle, TextureOptions, Ui, vec2};
use std::io::Cursor;

fn flag(ui: &mut Ui, language: &Language) {
    let id = Id::unique(("language-flag", language.code));
    let cached = ui.ctx().data(|d| d.get_temp::<TextureHandle>(id));
    let texture = cached.unwrap_or_else(|| {
        let mut png = png::Decoder::new(Cursor::new(language.flag)).read_info().unwrap();
        let mut pixels = vec![0; png.output_buffer_size().unwrap()];
        let frame = png.next_frame(&mut pixels).unwrap();
        let image = ColorImage::from_rgba_unmultiplied([frame.width as usize, frame.height as usize], &pixels);
        let handle = ui.ctx().load_texture(language.code, image, TextureOptions::LINEAR);
        ui.ctx().data_mut(|d| d.insert_temp(id, handle.clone()));
        handle
    });
    ui.image((texture.id(), vec2(22.0, 16.5)));
}

pub fn picker(ui: &mut Ui, commands: &mut Vec<Command>) {
    let selected = current();
    ui.horizontal_wrapped(|ui| {
        ui.label(tr("App language"));
        ui.add_space(6.0);
        flag(ui, selected);
        egui::ComboBox::from_id_salt("app-language").width(156.0).height(330.0).selected_text(selected.name).show_ui(
            ui,
            |ui| {
                for (choice, language) in LANGUAGES.iter().enumerate() {
                    ui.horizontal(|ui| {
                        flag(ui, language);
                        if ui.selectable_label(selected.code == language.code, language.name).clicked() {
                            commands.push(Command::Set { key: "language", choice });
                            ui.close();
                        }
                    });
                }
            },
        );
    });
}
