use crate::{App, menu, theme::Palette};
use eframe::egui::{
    self, Color32, Id, Painter, Rect, RichText, Shape, Stroke, TextureHandle, pos2, vec2,
};
use jacaplan_core::{
    Command, CommentImage, MAX_COMMENT_IMAGE_BYTES, MAX_COMMENT_IMAGES, TaskComment, TaskId,
};
use std::{io::Cursor, path::Path};

/// Size of the corner mark that shows a task has a comment.
pub(super) const MARKER: f32 = 8.0;
const THUMBNAIL_SIZE: u32 = 420;

pub(super) struct CommentDraft {
    pub(super) id: TaskId,
    text: String,
    images: Vec<CommentImage>,
    // Cache failed decodes as well as textures so a redraw does not retry a bad picture.
    textures: Vec<Option<Option<TextureHandle>>>,
    existing: bool,
    error: Option<String>,
    focus: bool,
}

impl CommentDraft {
    pub(super) fn new(id: TaskId, comment: Option<&TaskComment>) -> Self {
        let comment = comment.cloned().unwrap_or_default();
        Self {
            id,
            textures: vec![None; comment.images.len()],
            existing: !comment.is_empty(),
            text: comment.text,
            images: comment.images,
            error: None,
            focus: true,
        }
    }

    fn comment(&self) -> TaskComment {
        TaskComment {
            text: self.text.clone(),
            images: self.images.clone(),
        }
    }

    /// Add a PNG or JPEG file. Errors are shown in the dialog.
    pub(super) fn add_image(&mut self, name: &str, bytes: Vec<u8>) {
        if self.images.len() >= MAX_COMMENT_IMAGES {
            self.error = Some(format!(
                "A comment can hold at most {MAX_COMMENT_IMAGES} pictures."
            ));
            return;
        }
        if bytes.len() > MAX_COMMENT_IMAGE_BYTES {
            self.error = Some(format!(
                "{name} is larger than {} MiB.",
                MAX_COMMENT_IMAGE_BYTES / (1024 * 1024)
            ));
            return;
        }
        match CommentImage::new(name, bytes) {
            Ok(image) => {
                self.images.push(image);
                self.textures.push(None);
                self.error = None;
            }
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    fn add_file(&mut self, path: &Path) {
        let name = path.file_name().map_or_else(
            || "Picture".into(),
            |name| name.to_string_lossy().into_owned(),
        );
        match std::fs::metadata(path) {
            Ok(metadata) if metadata.len() > MAX_COMMENT_IMAGE_BYTES as u64 => {
                self.error = Some(format!(
                    "{name} is larger than {} MiB.",
                    MAX_COMMENT_IMAGE_BYTES / (1024 * 1024)
                ));
            }
            _ => match std::fs::read(path) {
                Ok(bytes) => self.add_image(&name, bytes),
                Err(error) => self.error = Some(format!("Couldn’t read {name}: {error}")),
            },
        }
    }

    fn texture(&mut self, ctx: &egui::Context, index: usize) -> Option<TextureHandle> {
        comment_texture(
            ctx,
            self.id,
            index,
            &self.images[index],
            &mut self.textures[index],
        )
    }
}

fn comment_texture(
    ctx: &egui::Context,
    task: TaskId,
    index: usize,
    image: &CommentImage,
    cached: &mut Option<Option<TextureHandle>>,
) -> Option<TextureHandle> {
    cached
        .get_or_insert_with(|| {
            let mut reader = image::ImageReader::new(Cursor::new(&image.data))
                .with_guessed_format()
                .ok()?;
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(8192);
            limits.max_image_height = Some(8192);
            limits.max_alloc = Some(128 * 1024 * 1024);
            reader.limits(limits);
            let decoded = reader.decode().ok()?;
            let decoded = if decoded.width().max(decoded.height()) > THUMBNAIL_SIZE {
                decoded.thumbnail(THUMBNAIL_SIZE, THUMBNAIL_SIZE)
            } else {
                decoded
            }
            .to_rgba8();
            let size = [decoded.width() as usize, decoded.height() as usize];
            let pixels = egui::ColorImage::from_rgba_unmultiplied(size, decoded.as_raw());
            Some(ctx.load_texture(
                format!("comment-{task}-{index}-{}", image.name),
                pixels,
                egui::TextureOptions::LINEAR,
            ))
        })
        .clone()
}

#[derive(Default)]
pub(crate) struct CommentPreview {
    textures: Vec<Option<Option<TextureHandle>>>,
}

impl CommentPreview {
    pub(crate) fn show_images(&mut self, ui: &mut egui::Ui, task: TaskId, comment: &TaskComment) {
        self.textures.resize_with(comment.images.len(), || None);
        for (index, (image, cache)) in comment.images.iter().zip(&mut self.textures).enumerate() {
            ui.label(RichText::new(&image.name).small());
            if let Some(texture) = comment_texture(ui.ctx(), task, index, image, cache) {
                let size = texture.size_vec2();
                let scale = (ui.available_width() / size.x).min(160.0 / size.y).min(1.0);
                ui.add(
                    egui::Image::new(&texture)
                        .fit_to_exact_size(size * scale)
                        .alt_text(&image.name),
                );
            } else {
                ui.weak("This picture can’t be shown.");
            }
        }
    }
}

/// Paint the small triangle in the top-right corner of a cell.
pub(super) fn paint_marker(painter: &Painter, cell: Rect, color: Color32) {
    let corner = cell.right_top();
    painter.add(Shape::convex_polygon(
        vec![
            corner + vec2(-MARKER, 0.0),
            corner,
            corner + vec2(0.0, MARKER),
        ],
        color,
        Stroke::NONE,
    ));
}

/// The area that shows the comment when hovered.
pub(super) fn marker_rect(cell: Rect) -> Rect {
    Rect::from_min_max(
        pos2(cell.right() - MARKER - 4.0, cell.top()),
        pos2(cell.right(), cell.top() + MARKER + 4.0),
    )
}

pub(super) fn marker_hover(comment: &TaskComment) -> String {
    let summary = comment.summary(280);
    format!("Comment\n{summary}\n\nRight-click the task to open the comment.")
}

enum Outcome {
    Save,
    Delete,
    Cancel,
}

impl App {
    pub(super) fn open_comment(&mut self, id: TaskId) {
        if self.project_access().tasks.read
            && (self.can_edit_task_details() || self.session.plan().comments.contains_key(&id))
            && self.finish_edit()
        {
            self.select(id, false);
            self.comment = Some(CommentDraft::new(id, self.session.plan().comments.get(&id)));
        }
    }

    pub(super) fn delete_comment(&mut self, id: TaskId) {
        if self.command(Command::SetTaskComment { id, comment: None }) {
            self.status = Some(if self.workspace.is_some() {
                "Comment change queued for sync.".into()
            } else {
                "Comment deleted".into()
            });
        }
    }

    pub(super) fn show_comment(&mut self, ctx: &egui::Context, mut draft: CommentDraft) {
        let plan = self.session.plan();
        let Some(index) = plan.index(draft.id) else {
            return;
        };
        let task_name = plan.tasks[index].name.clone();
        let writable = self.can_edit_task_details();
        let dropped: Vec<_> = ctx.input(|input| {
            input
                .raw
                .dropped_files
                .iter()
                .filter(|_| writable)
                .map(|file| (file.path.clone(), file.name.clone(), file.bytes.clone()))
                .collect()
        });
        for (path, name, bytes) in dropped {
            if let Some(path) = path {
                draft.add_file(&path);
            } else if let Some(bytes) = bytes {
                draft.add_image(&name, bytes.to_vec());
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        let mut pick = false;
        let mut remove = None;
        let modal = egui::Modal::new(Id::new("task-comment")).show(ctx, |ui| {
            ui.set_width(470.0);
            let palette = Palette::ui(ui);
            ui.heading(if !writable {
                "Task comment"
            } else if draft.existing {
                "Edit comment"
            } else {
                "New comment"
            });
            ui.label(RichText::new(format!("#{}  ·  {task_name}", draft.id)).weak());
            ui.add_space(4.0);
            if writable {
                let text = ui.add(
                    egui::TextEdit::multiline(&mut draft.text)
                        .id(Id::new("task-comment-text"))
                        .hint_text("Type a comment")
                        .desired_rows(6)
                        .desired_width(f32::INFINITY),
                );
                if std::mem::take(&mut draft.focus) {
                    text.request_focus();
                }
            } else {
                egui::ScrollArea::vertical()
                    .id_salt("comment-text")
                    .max_height(180.0)
                    .show(ui, |ui| {
                        ui.add(egui::Label::new(&draft.text).selectable(true));
                    });
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Pictures").strong());
                if writable {
                    ui.label(
                        RichText::new(format!(
                            "{} of {MAX_COMMENT_IMAGES} · PNG or JPEG · drop files here",
                            draft.images.len()
                        ))
                        .weak()
                        .size(12.0),
                    );
                }
            });
            if !draft.images.is_empty() {
                egui::ScrollArea::vertical()
                    .max_height((ctx.screen_rect().height() - 420.0).max(160.0))
                    .show(ui, |ui| {
                        for index in 0..draft.images.len() {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&draft.images[index].name).size(12.0));
                                if ui
                                    .add_enabled(writable, egui::Button::new("Remove").small())
                                    .on_hover_text("Remove this picture from the comment")
                                    .clicked()
                                {
                                    remove = Some(index);
                                }
                            });
                            if let Some(texture) = draft.texture(ctx, index) {
                                let size = texture.size_vec2();
                                let scale = (ui.available_width() / size.x).min(1.0);
                                ui.add(egui::Image::new(&texture).fit_to_exact_size(size * scale));
                            } else {
                                ui.label(
                                    RichText::new("This picture can’t be shown.")
                                        .color(palette.critical_text),
                                );
                            }
                            ui.add_space(4.0);
                        }
                    });
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                pick = ui
                    .add_enabled(
                        writable && draft.images.len() < MAX_COMMENT_IMAGES,
                        egui::Button::new("Add picture…"),
                    )
                    .clicked();
            }
            if let Some(error) = &draft.error {
                ui.label(RichText::new(error).color(ui.visuals().error_fg_color));
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if !writable {
                    return ui.button("Close").clicked().then_some(Outcome::Cancel);
                }
                let save = crate::dialogs::primary(ui, "Save comment");
                let cancel = ui.button("Cancel").clicked();
                let delete = draft.existing
                    && menu::item_with(ui, "Delete comment", true, None, true).clicked();
                if save {
                    Some(Outcome::Save)
                } else if delete {
                    Some(Outcome::Delete)
                } else if cancel {
                    Some(Outcome::Cancel)
                } else {
                    None
                }
            })
            .inner
        });
        if let Some(index) = remove {
            draft.images.remove(index);
            draft.textures.remove(index);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if pick
            && let Some(paths) = crate::file_dialog(None)
                .add_filter("Pictures", &["png", "jpg", "jpeg"])
                .pick_files()
        {
            for path in paths {
                draft.add_file(&path);
            }
        }
        let closed = modal.should_close();
        let outcome = modal.inner.or_else(|| closed.then_some(Outcome::Cancel));
        match outcome {
            Some(Outcome::Save) => {
                let comment = draft.comment();
                let empty = comment.is_empty();
                if self.command(Command::SetTaskComment {
                    id: draft.id,
                    comment: Some(comment),
                }) {
                    self.status = Some(if self.workspace.is_some() {
                        "Comment change queued for sync.".into()
                    } else if empty {
                        "Comment deleted".into()
                    } else {
                        "Comment saved".into()
                    });
                } else {
                    // `command` shows the problem; keep the draft so no typing is lost.
                    self.comment = Some(draft);
                }
            }
            Some(Outcome::Delete) => self.delete_comment(draft.id),
            Some(Outcome::Cancel) => {}
            None => self.comment = Some(draft),
        }
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use crate::{App, configure, tests::frame};
    use eframe::egui::{self, Context, Event, Modifiers, PointerButton, Pos2, Shape};
    use jacaplan_core::TaskId;

    fn find(output: &egui::FullOutput, label: &str) -> Option<Pos2> {
        output.shapes.iter().find_map(|item| match &item.shape {
            Shape::Text(text) if text.galley.job.text == label => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        })
    }

    fn click(app: &mut App, ctx: &Context, label: &str, button: PointerButton) {
        let output = frame(app, ctx, vec![]);
        let pos = find(&output, label).unwrap_or_else(|| panic!("{label} is visible"));
        crate::tests::click_at(app, ctx, pos, button, 6);
    }

    /// Filled triangles drawn in the comment marker shape.
    fn markers(output: &egui::FullOutput) -> usize {
        output
            .shapes
            .iter()
            .filter(|item| {
                matches!(&item.shape, Shape::Path(path)
                    if path.points.len() == 3
                        && (path.points[1].x - path.points[0].x - super::MARKER).abs() < 0.01
                        && (path.points[2].y - path.points[1].y - super::MARKER).abs() < 0.01)
            })
            .count()
    }

    #[test]
    fn right_click_adds_a_comment_marks_the_task_and_deletes_it() {
        let ctx = Context::default();
        configure(&ctx);
        let mut app = crate::tests::example_app();
        let task = TaskId(3);
        let name = app.session.plan().tasks[app.session.plan().index(task).unwrap()]
            .name
            .clone();
        assert_eq!(markers(&frame(&mut app, &ctx, vec![])), 0);

        click(&mut app, &ctx, &name, PointerButton::Secondary);
        click(&mut app, &ctx, "Add comment…", PointerButton::Primary);
        assert!(app.comment.is_some());
        frame(
            &mut app,
            &ctx,
            vec![Event::Text("Waiting on the supplier".into())],
        );
        app.comment.as_mut().unwrap().add_image("pin.png", {
            let mut bytes = Vec::new();
            image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 90, 200, 255]))
                .write_to(
                    &mut std::io::Cursor::new(&mut bytes),
                    image::ImageFormat::Png,
                )
                .unwrap();
            bytes
        });
        let output = frame(&mut app, &ctx, vec![]);
        assert!(find(&output, "pin.png").is_some());
        assert!(
            output
                .textures_delta
                .set
                .iter()
                .any(|(_, delta)| { delta.image.size() == [4, 4] })
        );
        click(&mut app, &ctx, "Save comment", PointerButton::Primary);
        assert!(app.comment.is_none());
        let comment = &app.session.plan().comments[&task];
        assert_eq!(comment.text, "Waiting on the supplier");
        assert_eq!(comment.images.len(), 1);
        assert!(app.dirty());
        assert_eq!(markers(&frame(&mut app, &ctx, vec![])), 1);

        app.open_task_information(task, &ctx);
        let mut picture = false;
        let mut information = frame(&mut app, &ctx, vec![]);
        for _ in 0..6 {
            picture |= information
                .textures_delta
                .set
                .iter()
                .any(|(_, delta)| delta.image.size() == [4, 4]);
            information = frame(&mut app, &ctx, vec![]);
        }
        assert!(find(&information, "Waiting on the supplier").is_some());
        assert!(find(&information, "pin.png").is_some());
        assert!(picture);

        click(
            &mut app,
            &ctx,
            "Waiting on the supplier",
            PointerButton::Primary,
        );
        frame(
            &mut app,
            &ctx,
            vec![crate::tests::key(egui::Key::A, Modifiers::COMMAND)],
        );
        frame(
            &mut app,
            &ctx,
            vec![Event::Text("Supplier confirmed".into())],
        );
        click(&mut app, &ctx, "Save changes", PointerButton::Primary);
        let comment = &app.session.plan().comments[&task];
        assert_eq!(comment.text, "Supplier confirmed");
        assert_eq!(comment.images.len(), 1);
        assert_eq!(comment.images[0].name, "pin.png");
        frame(
            &mut app,
            &ctx,
            vec![crate::tests::key(egui::Key::Escape, Modifiers::NONE)],
        );
        assert!(app.task_information.is_none());

        click(&mut app, &ctx, &name, PointerButton::Secondary);
        click(&mut app, &ctx, "Edit comment…", PointerButton::Primary);
        assert_eq!(
            app.comment.as_ref().map(|draft| draft.text.as_str()),
            Some("Supplier confirmed")
        );
        click(&mut app, &ctx, "Delete comment", PointerButton::Primary);
        assert!(app.session.plan().comments.is_empty());
        assert_eq!(markers(&frame(&mut app, &ctx, vec![])), 0);

        app.command(jacaplan_core::Command::Undo);
        assert!(app.session.plan().comments.contains_key(&task));
    }
}
