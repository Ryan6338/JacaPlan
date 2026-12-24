use std::{sync::mpsc, thread};

use eframe::egui::{Context, ViewportId};

pub fn start<T: Send + 'static>(
    ctx: &Context,
    viewport: ViewportId,
    task: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<mpsc::Receiver<Result<T, String>>, String> {
    let (sender, receiver) = mpsc::channel();
    let context = ctx.clone();
    thread::Builder::new()
        .name("project-server".into())
        .spawn(move || {
            if sender.send(task()).is_err() {
                return;
            }
            context.request_repaint_of(viewport);
            // The editor collects outstanding results if a pop-out closes.
            if viewport != ViewportId::ROOT {
                context.request_repaint_of(ViewportId::ROOT);
            }
        })
        .map_err(|_| "Could not start the project server request.".to_owned())?;
    Ok(receiver)
}

pub fn poll<T>(
    receiver: &mut Option<mpsc::Receiver<Result<T, String>>>,
) -> Option<Result<T, String>> {
    let result = match receiver.as_ref()?.try_recv() {
        Ok(result) => result,
        Err(mpsc::TryRecvError::Empty) => return None,
        Err(mpsc::TryRecvError::Disconnected) => {
            Err("The project server request ended unexpectedly.".into())
        }
    };
    *receiver = None;
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polling_keeps_pending_requests_and_consumes_terminal_results_once() {
        let (sender, receiver) = mpsc::channel();
        let mut request = Some(receiver);
        assert_eq!(poll(&mut request), None);
        sender.send(Ok(7)).unwrap();
        assert_eq!(poll(&mut request), Some(Ok(7)));
        assert_eq!(poll(&mut request), None);
        let (sender, receiver) = mpsc::channel::<Result<(), String>>();
        drop(sender);
        let mut request = Some(receiver);
        assert!(poll(&mut request).unwrap().is_err());
        assert!(request.is_none());
    }
}
