use eframe::egui::{
    self, Color32, CornerRadius, Frame, Id, Margin, Modal, ModalResponse, RichText, Shadow, Stroke,
    emath::easing,
};

use super::App;
use super::theme::Palette;
use super::widgets;

pub(super) fn styled_modal<T>(
    ctx: &egui::Context,
    id: Id,
    palette: &Palette,
    fade: f32,
    content: impl FnOnce(&mut egui::Ui) -> T,
) -> ModalResponse<T> {
    let alpha = fade.clamp(0.05, 1.0);
    let backdrop_alpha = ((if palette.dark { 135.0 } else { 85.0 }) * alpha).round() as u8;

    let frame = Frame::new()
        .fill(palette.bg_panel)
        .stroke(Stroke::new(1.0, palette.border_strong))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(18))
        .shadow(Shadow {
            offset: [0, 12],
            blur: 32,
            spread: 0,
            color: Color32::from_black_alpha(if palette.dark { 145 } else { 42 }),
        });

    Modal::new(id)
        .frame(frame)
        .backdrop_color(Color32::from_black_alpha(backdrop_alpha))
        .show(ctx, |ui| {
            ui.multiply_opacity(alpha);
            content(ui)
        })
}

impl App {
    pub(super) fn show_confirm_modals(&mut self, ctx: &egui::Context, palette: &Palette) {
        let close_fade = ctx.animate_bool_with_time_and_easing(
            Id::unique("close-dirty-tab-fade"),
            self.confirm_close.is_some(),
            0.16,
            easing::cubic_out,
        );
        if let Some(id) = self.confirm_close {
            let response = styled_modal(
                ctx,
                Id::unique("close-dirty-tab"),
                palette,
                close_fade,
                |ui| {
                    ui.set_min_width(320.0);
                    ui.label(
                        RichText::new("Discard unsaved changes?")
                            .size(16.0)
                            .color(palette.text_primary)
                            .strong(),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            "Closing the tab discards its draft and stops any request in progress.",
                        )
                        .color(palette.text_secondary),
                    );
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        if ui.button("Keep editing").clicked() {
                            self.confirm_close = None;
                            self.focus_url = true;
                        }
                        if widgets::danger_button(ui, true, "Discard and close", palette).clicked()
                        {
                            self.close_tab(id);
                            self.confirm_close = None;
                            self.focus_url = true;
                        }
                    });
                },
            );
            if response.should_close() {
                self.confirm_close = None;
                self.focus_url = true;
            }
        }

        let quit_fade = ctx.animate_bool_with_time_and_easing(
            Id::unique("confirm-exit-fade"),
            self.confirm_quit,
            0.16,
            easing::cubic_out,
        );
        if self.confirm_quit {
            let mut discard = false;
            let mut cancel = false;
            let modal = styled_modal(ctx, Id::unique("confirm-exit"), palette, quit_fade, |ui| {
                ui.set_min_width(320.0);
                ui.label(
                    RichText::new("Quit Pulse HTTP?")
                        .size(16.0)
                        .color(palette.text_primary)
                        .strong(),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Unsaved drafts and requests in progress will be discarded.")
                        .color(palette.text_secondary),
                );
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    cancel = ui.button("Keep open").clicked();
                    discard =
                        widgets::danger_button(ui, true, "Discard and quit", palette).clicked();
                });
            });
            if cancel || modal.should_close() {
                self.confirm_quit = false;
            }
            if discard {
                self.quit_approved = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
}
