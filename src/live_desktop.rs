use crate::{App, ScheduleView, TaskId};
use eframe::egui::{self, ColorImage, Context, Event, RawInput};
use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
use jacaplan_mcp::desktop::{ChangeSet, ControlsQuery, Listener, Modifiers, Request, Response};
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

mod changes;
mod controls;
mod playback;
mod reads;

use changes::{Batch, EditBase, Edits, Mode};
use controls::Controls;
use playback::{GuiInput, Playback};

const WINDOW_TIMEOUT: Duration = Duration::from_secs(5);
const CAPTURE_REPAINT: Duration = Duration::from_millis(25);
const REQUEST_REPAINT: Duration = Duration::from_millis(50);
const BATCH_TIMEOUT: Duration = Duration::from_secs(10);

pub(super) struct Bridge {
    _listener: Listener,
    inbox: mpsc::Receiver<Pending>,
    pending: Option<Pending>,
    capture_until: Option<Instant>,
    edits: Edits,
    playback: Playback,
    widgets: Controls,
    read_controls: Option<(ControlsQuery, Reply)>,
    local_panel: egui::Rect,
    remote_input_frame: bool,
}

pub(super) struct Pending {
    request: WindowRequest,
    reply: Reply,
}

enum WindowRequest {
    Tool(Request),
    BeginEdit { expected_revision: String },
    FinishEdit { batch: Box<Batch>, mode: Mode },
}

pub(super) struct Reply {
    sender: mpsc::Sender<WindowReply>,
    deadline: Instant,
}

enum WindowReply {
    Data(Response),
    Frame(Arc<ColorImage>),
    EditBase(EditBase),
}

impl WindowRequest {
    fn allowed_in_gui_mode(&self) -> bool {
        matches!(
            self,
            Self::Tool(
                Request::State
                    | Request::Controls { .. }
                    | Request::Capture
                    | Request::Tasks { .. }
                    | Request::Resources { .. }
                    | Request::Plan { .. }
                    | Request::QueueInput { .. }
                    | Request::StopQueue { .. }
            )
        )
    }
}

fn gui_only_error() -> Response {
    Response::error(
        "gui_only",
        "Use queue_live_inputs to operate the visible controls",
    )
}

impl Reply {
    fn send(self, response: Response) {
        let _ = self.sender.send(WindowReply::Data(response));
    }
}

impl WindowReply {
    fn into_response(self) -> Response {
        match self {
            Self::Data(response) => response,
            Self::Frame(frame) => encode_frame(&frame),
            Self::EditBase(_) => unreachable!("Edit snapshots are consumed by the desktop bridge"),
        }
    }
}

impl Bridge {
    pub(super) fn start(path: &Path, ctx: &Context, gui_only: bool) -> anyhow::Result<Self> {
        let (sender, inbox) = mpsc::channel();
        ctx.enable_accesskit();
        let ctx = ctx.clone();
        let edits = Edits::new()?;
        let listener = Listener::start(path, move |request| dispatch(request, &ctx, &sender))?;
        Ok(Self {
            _listener: listener,
            inbox,
            pending: None,
            capture_until: None,
            edits,
            playback: Playback::new(gui_only),
            remote_input_frame: false,
            widgets: Controls::default(),
            read_controls: None,
            local_panel: egui::Rect::NOTHING,
        })
    }

    pub(super) fn receive(&mut self, ctx: &Context, raw: &mut RawInput) {
        if raw.viewport_id != egui::ViewportId::ROOT {
            return;
        }
        // Keep the live widget tree available if a platform screen reader detaches.
        ctx.enable_accesskit();
        self.remote_input_frame = false;
        let local_input = self.playback.handle_local_input(raw);
        for event in &raw.events {
            if let Event::Screenshot {
                user_data, image, ..
            } = event
                && let Some(reply) = user_data
                    .data
                    .as_ref()
                    .and_then(|data| data.downcast_ref::<Reply>())
                && Instant::now() < reply.deadline
            {
                let _ = reply.sender.send(WindowReply::Frame(Arc::clone(image)));
                self.capture_until = None;
            }
        }
        while let Ok(mut pending) = self.inbox.try_recv() {
            if Instant::now() >= pending.reply.deadline {
                pending.reply.send(Response::error(
                    "desktop_timeout",
                    "The desktop request expired",
                ));
                continue;
            }
            if let WindowRequest::Tool(Request::Input { input }) = pending.request {
                if self.playback.gui_only {
                    pending.reply.send(gui_only_error());
                    continue;
                }
                match GuiInput::prepare(input) {
                    Ok(command) => {
                        if let Err(error) = command.deliver(ctx, raw, &self.widgets) {
                            pending
                                .reply
                                .send(Response::error("target_unavailable", error.to_string()));
                            continue;
                        }
                    }
                    Err(message) => {
                        pending
                            .reply
                            .send(Response::error("invalid_input", message));
                        continue;
                    }
                }
                self.remote_input_frame = true;
                pending.request = WindowRequest::Tool(Request::State);
            }
            self.pending = Some(pending);
            break;
        }
        let stopping = self.pending.as_ref().is_some_and(|pending| {
            matches!(
                pending.request,
                WindowRequest::Tool(Request::StopQueue { .. })
            )
        });
        if !stopping
            && !local_input
            && !ctx.input(|input| input.pointer.any_down())
            && raw.screen_rect.is_none_or(|rect| rect == ctx.screen_rect())
            && self.playback.play_next(Instant::now(), |command| {
                command.deliver(ctx, raw, &self.widgets)
            })
        {
            self.remote_input_frame = true;
        }
        self.playback.schedule_repaint(ctx);
    }

    pub(super) fn controls(&mut self, ctx: &Context) {
        self.local_panel = self.playback.controls(ctx, self.remote_input_frame);
    }

    pub(super) fn after_draw(&mut self, ctx: &Context) {
        self.widgets = Controls::read(ctx, self.local_panel);
        if let Some((query, reply)) = self.read_controls.take() {
            reply.send(self.widgets.page(query));
        }
        self.repaint_capture(ctx);
    }

    pub(super) fn take(&mut self) -> Option<Pending> {
        self.pending.take()
    }

    fn capture(&mut self, ctx: &Context, reply: Reply) {
        // The native renderer delivers the image on a later egui pass.
        self.capture_until = Some(reply.deadline);
        ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::new(
            reply,
        )));
    }

    pub(super) fn repaint_capture(&self, ctx: &Context) {
        if self
            .capture_until
            .is_some_and(|deadline| Instant::now() < deadline)
        {
            ctx.request_repaint_after(CAPTURE_REPAINT);
        }
    }
}

fn dispatch(request: Request, ctx: &Context, sender: &mpsc::Sender<Pending>) -> Response {
    let (changes, mode) = match request {
        Request::PreviewChanges { changes } => (changes, Mode::Preview),
        Request::EditPlan { changes } => (changes, Mode::Apply),
        request => {
            return window_request(
                WindowRequest::Tool(request),
                ctx,
                sender,
                Instant::now() + WINDOW_TIMEOUT,
            )
            .into_response();
        }
    };
    let deadline = Instant::now() + BATCH_TIMEOUT;
    let ChangeSet {
        expected_revision,
        operations,
    } = changes;
    let base = match window_request(
        WindowRequest::BeginEdit { expected_revision },
        ctx,
        sender,
        deadline,
    ) {
        WindowReply::EditBase(base) => base,
        reply => return reply.into_response(),
    };
    let batch = match Batch::prepare(base, operations, mode, deadline) {
        Ok(batch) => Box::new(batch),
        Err(error) => return error,
    };
    window_request(
        WindowRequest::FinishEdit { batch, mode },
        ctx,
        sender,
        deadline,
    )
    .into_response()
}

fn window_request(
    request: WindowRequest,
    ctx: &Context,
    sender: &mpsc::Sender<Pending>,
    deadline: Instant,
) -> WindowReply {
    let (reply, response) = mpsc::channel();
    if sender
        .send(Pending {
            request,
            reply: Reply {
                sender: reply,
                deadline,
            },
        })
        .is_err()
    {
        return WindowReply::Data(Response::error(
            "desktop_closed",
            "The JacaPlan window has closed",
        ));
    }
    loop {
        ctx.request_repaint();
        let wait = REQUEST_REPAINT.min(deadline.saturating_duration_since(Instant::now()));
        match response.recv_timeout(wait) {
            Ok(reply) => return reply,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return WindowReply::Data(Response::error(
                    "desktop_closed",
                    "The JacaPlan window has closed",
                ));
            }
            Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() < deadline => {}
            Err(mpsc::RecvTimeoutError::Timeout) => {
                return WindowReply::Data(Response::error(
                    "desktop_timeout",
                    "The JacaPlan window did not reply in time",
                ));
            }
        }
    }
}

impl App {
    pub(super) fn process_live_request(
        &mut self,
        ctx: &Context,
        pending: Pending,
    ) -> Option<Reply> {
        let Pending { request, reply } = pending;
        // The local mode control is drawn between receiving and handling a request.
        if self
            .live_desktop
            .as_ref()
            .is_some_and(|bridge| bridge.playback.gui_only)
            && !request.allowed_in_gui_mode()
        {
            reply.send(gui_only_error());
            return None;
        }
        let request = match request {
            WindowRequest::BeginEdit { expected_revision } => {
                let response = match self.begin_live_edit(ctx, &expected_revision) {
                    Ok(base) => WindowReply::EditBase(base),
                    Err(error) => WindowReply::Data(error),
                };
                let _ = reply.sender.send(response);
                return None;
            }
            WindowRequest::FinishEdit { batch, mode } => {
                reply.send(self.finish_live_edit(ctx, *batch, mode));
                return None;
            }
            WindowRequest::Tool(request) => request,
        };
        match request {
            Request::Controls { query } => {
                self.live_desktop.as_mut().unwrap().read_controls = Some((query, reply));
                None
            }
            Request::QueueInput { commands } => {
                let playback = &mut self.live_desktop.as_mut().unwrap().playback;
                reply.send(playback.submit(commands));
                ctx.request_repaint();
                None
            }
            Request::StopQueue { queue_id } => {
                let playback = &mut self.live_desktop.as_mut().unwrap().playback;
                reply.send(playback.stop_id(queue_id));
                None
            }
            Request::Capture => {
                if let Some(bridge) = &mut self.live_desktop {
                    bridge.capture(ctx, reply);
                }
                None
            }
            Request::Tasks {
                offset,
                limit,
                search,
            } => {
                reply.send(self.live_tasks(offset, limit, search));
                None
            }
            Request::Resources {
                offset,
                limit,
                search,
            } => {
                reply.send(self.live_resources(offset, limit, search));
                None
            }
            Request::Plan { query } => {
                reply.send(self.read_live_plan(query));
                None
            }
            Request::ApplyPreview { preview } => {
                reply.send(self.apply_live_preview(ctx, &preview.preview_id));
                None
            }
            Request::ChangeHistory { edit } => {
                reply.send(self.change_live_history(ctx, edit));
                None
            }
            Request::PreviewChanges { .. } | Request::EditPlan { .. } => {
                unreachable!("Batches are staged in the desktop bridge")
            }
            Request::State | Request::Input { .. } => Some(reply),
            Request::ShowView { view } => self.live_navigation(view, None, reply),
            Request::SelectTask { task_id } => {
                self.live_navigation(ScheduleView::Gantt, Some(TaskId(task_id)), reply)
            }
        }
    }

    fn live_navigation(
        &mut self,
        view: ScheduleView,
        task: Option<TaskId>,
        reply: Reply,
    ) -> Option<Reply> {
        if !self.plan_window_visible() || self.shared_projects.is_open() || self.modal_open() {
            reply.send(Response::error(
                "desktop_busy",
                "Return to the main plan view before navigating",
            ));
            return None;
        }
        if !self.view_readable(view) {
            reply.send(Response::error(
                "view_unavailable",
                "Your project access does not allow this view",
            ));
            return None;
        }
        if task.is_some_and(|id| self.session.plan().index(id).is_none()) {
            reply.send(Response::error(
                "unknown_task",
                "Choose a task ID from list_live_tasks",
            ));
            return None;
        }
        let ready = if self.view == view && task.is_some() {
            self.finish_edit()
        } else {
            self.show_schedule_view(view)
        };
        if !ready {
            reply.send(Response::error(
                "desktop_busy",
                "Finish the current edit before navigating",
            ));
            return None;
        }
        if let Some(id) = task {
            self.select(id, true);
        }
        Some(reply)
    }

    fn plan_window_visible(&self) -> bool {
        self.walkthrough.is_none() && !self.master_visible && self.shared_master.is_none()
    }

    pub(super) fn reply_live_state(&self, reply: Reply) {
        reply.send(Response::data(self.live_state()));
    }

    fn live_state(&self) -> Value {
        let plan_visible = self.plan_window_visible();
        let selected = self
            .selected
            .filter(|_| plan_visible && self.view_readable(ScheduleView::Gantt))
            .and_then(|id| self.session.plan().index(id))
            .map(|index| &self.session.plan().tasks[index]);
        json!({
            "playback": self.live_desktop.as_ref().map(|bridge| bridge.playback.status()),
            "window_title": self.window_title,
            "view": plan_visible.then_some(self.view),
            "plan_name": plan_visible.then_some(&self.session.plan().name),
            "revision": plan_visible.then(|| self.live_revision()),
            "selected_task": selected.map(|task| json!({"id": task.id.0, "name": task.name})),
            "dirty": plan_visible.then(|| self.dirty()),
            "dialog_open": self.modal_open() || self.shared_projects.is_open(),
            "can_undo": plan_visible && self.session.can_undo(),
            "can_redo": plan_visible && self.session.can_redo(),
            "status": self.status,
        })
    }
}

fn encode_frame(frame: &ColorImage) -> Response {
    let [width, height] = frame.size.map(|size| size as u32);
    let pixels = frame
        .pixels
        .iter()
        .flat_map(|pixel| pixel.to_array())
        .collect::<Vec<_>>();
    let mut png = Vec::new();
    match PngEncoder::new(&mut png).write_image(&pixels, width, height, ExtendedColorType::Rgba8) {
        Ok(()) if png.len() <= 10 * 1024 * 1024 => Response::capture(png, width, height),
        Ok(()) => Response::error(
            "capture_too_large",
            "Resize the JacaPlan window and capture again",
        ),
        Err(error) => Response::error("capture_failed", error.to_string()),
    }
}

fn egui_modifiers(input: Modifiers) -> egui::Modifiers {
    let mac = cfg!(target_os = "macos");
    let ctrl = input.control || (!mac && input.command);
    let mac_cmd = mac && input.command;
    egui::Modifiers {
        alt: input.alt,
        ctrl,
        shift: input.shift,
        mac_cmd,
        command: if mac { mac_cmd } else { ctrl },
    }
}
