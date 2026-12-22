//! One native file or folder picker per window, polled without blocking egui.

use eframe::egui;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};

pub type PickFuture = Pin<Box<dyn Future<Output = Option<PathBuf>>>>;

#[derive(Clone)]
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub struct FileFilter {
    pub name: &'static str,
    pub extensions: &'static [&'static str],
}

pub enum PickRequest {
    EditorSave {
        request: Box<PickRequest>,
        match_extension: bool,
    },
    OpenEditorFile(#[cfg_attr(target_os = "macos", allow(dead_code))] Vec<FileFilter>),
    #[allow(dead_code)] // Editor-lane migration, see docs/reference/non-blocking-pickers.md.
    OpenWorkbenchFile(Option<PathBuf>),
    SaveWorkbenchFile {
        name: String,
        extension: String,
    },
    SaveSessionLog,
    SaveDeviceCheckReport {
        name: String,
    },
    #[allow(dead_code)]
    Artwork,
    OpenWav,
    SaveAudio {
        name: String,
        aiff: bool,
    },
    #[allow(dead_code)]
    OpenTone,
    #[allow(dead_code)]
    SaveTone {
        name: String,
    },
    Folder,
    #[allow(dead_code)]
    OpenRigReport(PathBuf),
    #[allow(dead_code)]
    SaveRigReport,
}

impl PickRequest {
    pub fn editor_save(self, match_extension: bool) -> Self {
        Self::EditorSave {
            request: Box::new(self),
            match_extension,
        }
    }
}

#[cfg(not(test))]
impl PickRequest {
    fn save_directory(&self) -> Option<PathBuf> {
        use variax_workbench::output_paths;
        let directory = match self {
            Self::SaveSessionLog => output_paths::log_exports(),
            Self::SaveDeviceCheckReport { .. } => output_paths::device_check_reports(),
            Self::SaveRigReport => output_paths::report_copies(),
            Self::SaveWorkbenchFile { .. } | Self::SaveTone { .. } | Self::SaveAudio { .. } => {
                output_paths::file_copies()
            }
            _ => None,
        };
        output_paths::picker_directory(directory)
    }
}

#[cfg(all(not(test), not(target_os = "macos")))]
impl PickRequest {
    pub fn native(self) -> PickFuture {
        let dialog = rfd::AsyncFileDialog::new();
        let dialog = match self.save_directory() {
            Some(directory) => dialog.set_directory(directory),
            None => dialog,
        };
        match self {
            Self::EditorSave { request, .. } => request.native(),
            Self::OpenEditorFile(filters) => {
                let all: Vec<_> = filters
                    .iter()
                    .flat_map(|filter| filter.extensions)
                    .copied()
                    .collect();
                let mut dialog = dialog.add_filter("Editor files", &all);
                for filter in filters {
                    dialog = dialog.add_filter(filter.name, filter.extensions);
                }
                file_path(dialog.add_filter("All files", &["*"]).pick_file())
            }
            Self::OpenWorkbenchFile(home) => {
                let dialog = match home {
                    Some(home) => dialog.set_directory(home),
                    None => dialog,
                };
                file_path(
                    dialog
                        .add_filter(
                            "Workbench model, bank or collection",
                            &["vwm", "vwb", "l6c"],
                        )
                        .pick_file(),
                )
            }
            Self::SaveWorkbenchFile { name, extension } => file_path(
                dialog
                    .add_filter("Workbench document", &[extension])
                    .set_file_name(name)
                    .save_file(),
            ),
            Self::SaveDeviceCheckReport { name } => file_path(
                dialog
                    .add_filter("Device Check report", &["txt"])
                    .set_file_name(name)
                    .save_file(),
            ),
            Self::SaveSessionLog => file_path(
                dialog
                    .add_filter("Session log", &["jsonl"])
                    .set_file_name("workbench-session-log.jsonl")
                    .save_file(),
            ),
            Self::Artwork | Self::Folder => file_path(dialog.pick_folder()),
            Self::OpenWav => file_path(dialog.add_filter("PCM WAV", &["wav"]).pick_file()),
            Self::SaveAudio { name, aiff } => {
                let (label, extensions): (_, &[_]) = if aiff {
                    ("Exact-clock AIFF", &["aiff", "aif"])
                } else {
                    ("PCM WAV", &["wav"])
                };
                file_path(
                    dialog
                        .add_filter(label, extensions)
                        .set_file_name(name)
                        .save_file(),
                )
            }
            Self::OpenTone => file_path(dialog.pick_file()),
            Self::SaveTone { name } => file_path(dialog.set_file_name(name).save_file()),
            Self::OpenRigReport(dir) => file_path(
                dialog
                    .set_directory(dir)
                    .add_filter("Rig Check reports", &["txt"])
                    .pick_file(),
            ),
            Self::SaveRigReport => {
                file_path(dialog.set_file_name("rig-check-report.txt").save_file())
            }
        }
    }
}

#[cfg(all(not(test), not(target_os = "macos")))]
fn file_path(pick: impl Future<Output = Option<rfd::FileHandle>> + 'static) -> PickFuture {
    Box::pin(async move { pick.await.map(|file| file.path().to_path_buf()) })
}

#[cfg(all(not(test), target_os = "macos"))]
impl PickRequest {
    pub fn native(self) -> PickFuture {
        use variax_workbench::macos_dialog::Dialog;

        let directory = self.save_directory();
        let dialog = match self {
            Self::EditorSave { request, .. } => return request.native(),
            Self::Artwork | Self::Folder => Dialog::Folder,
            Self::SaveWorkbenchFile { name, extension } => {
                Dialog::save_in(name_with_extension(name, &extension), directory)
            }
            Self::SaveSessionLog => {
                Dialog::save_in("workbench-session-log.jsonl".into(), directory)
            }
            Self::SaveDeviceCheckReport { name } => Dialog::save_in(name, directory),
            Self::SaveRigReport => Dialog::save_in("rig-check-report.txt".into(), directory),
            Self::SaveAudio { name, aiff } => Dialog::save_in(
                name_with_extension(name, if aiff { "aiff" } else { "wav" }),
                directory,
            ),
            Self::SaveTone { name } => Dialog::save_in(name_with_extension(name, "l6t"), directory),
            Self::OpenWorkbenchFile(Some(home)) => Dialog::OpenIn(home),
            Self::OpenRigReport(home) => {
                if std::fs::create_dir_all(&home).is_ok()
                    && let Ok(home) = home.canonicalize()
                {
                    Dialog::OpenIn(home)
                } else {
                    Dialog::Open
                }
            }
            Self::OpenEditorFile(_)
            | Self::OpenWorkbenchFile(None)
            | Self::OpenWav
            | Self::OpenTone => Dialog::Open,
        };
        let shared = Arc::new(std::sync::Mutex::new((None, None::<Waker>)));
        let worker = Arc::clone(&shared);
        if std::thread::Builder::new()
            .name("mac-file-dialog".into())
            .spawn(move || {
                let path = dialog.select();
                let waker = {
                    let mut state = worker.lock().expect("file dialog state");
                    state.0 = Some(path);
                    state.1.take()
                };
                if let Some(waker) = waker {
                    waker.wake();
                }
            })
            .is_err()
        {
            return Box::pin(std::future::ready(None));
        }
        Box::pin(std::future::poll_fn(move |ctx| {
            let mut state = shared.lock().expect("file dialog state");
            if let Some(path) = state.0.take() {
                Poll::Ready(path)
            } else {
                state.1 = Some(ctx.waker().clone());
                Poll::Pending
            }
        }))
    }
}

#[cfg(all(not(test), target_os = "macos"))]
fn name_with_extension(name: String, extension: &str) -> String {
    if std::path::Path::new(&name).extension().is_some() {
        name
    } else {
        format!("{name}.{extension}")
    }
}

pub struct Picker<A> {
    pending: Option<Pending<A>>,
}

struct Pending<A> {
    action: Option<A>,
    future: PickFuture,
    selection: Option<Option<PathBuf>>,
}

impl<A> Default for Picker<A> {
    fn default() -> Self {
        Self { pending: None }
    }
}

struct Repaint(egui::Context);

impl Wake for Repaint {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.0.request_repaint();
    }
}

impl<A> Picker<A> {
    pub fn is_open(&self) -> bool {
        self.pending.is_some()
    }

    pub fn is_confirming(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|pending| pending.selection.is_some())
    }

    /// Reject a second request before constructing its native future.
    pub fn start(&mut self, action: A, launch: impl FnOnce() -> PickFuture) -> bool {
        if self.is_open() {
            return false;
        }
        self.pending = Some(Pending {
            action: Some(action),
            future: launch(),
            selection: None,
        });
        true
    }

    /// Drop the completion action while keeping the slot until the native picker closes.
    pub fn discard_if(&mut self, matches: impl FnOnce(&A) -> bool) {
        self.take_action_if(matches);
    }

    pub fn take_action_if(&mut self, matches: impl FnOnce(&A) -> bool) -> Option<A> {
        let pending = self.pending.as_mut()?;
        if pending.action.as_ref().is_some_and(matches) {
            pending.action.take()
        } else {
            None
        }
    }

    pub fn poll(&mut self, egui: &egui::Context) -> Option<(A, Option<PathBuf>)> {
        self.poll_with(egui, |_, _| Poll::Ready(()))
    }

    /// Keep the picker occupied while a selected destination needs confirmation.
    pub fn poll_with(
        &mut self,
        egui: &egui::Context,
        confirm: impl FnOnce(&mut A, &mut Option<PathBuf>) -> Poll<()>,
    ) -> Option<(A, Option<PathBuf>)> {
        let pending = self.pending.as_mut()?;
        if pending.selection.is_none() {
            let waker = Waker::from(Arc::new(Repaint(egui.clone())));
            let Poll::Ready(path) = pending
                .future
                .as_mut()
                .poll(&mut Context::from_waker(&waker))
            else {
                return None;
            };
            pending.selection = Some(path);
        }
        let selection = pending.selection.as_mut().expect("the ready selection");
        if let Some(action) = &mut pending.action
            && confirm(action, selection).is_pending()
        {
            return None;
        }
        let pending = self.pending.take().expect("the ready picker");
        pending
            .action
            .map(|action| (action, pending.selection.flatten()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    #[test]
    fn pending_picker_ignores_duplicates_and_returns_one_result() {
        let context = egui::Context::default();
        let ready = Rc::new(Cell::new(false));
        let ready_to_poll = ready.clone();
        let mut picker = Picker::default();
        assert!(picker.start(7, || Box::pin(std::future::poll_fn(move |_| {
            if ready_to_poll.get() {
                Poll::Ready(Some("destination.vwm".into()))
            } else {
                Poll::Pending
            }
        }))));
        assert!(picker.poll(&context).is_none());
        assert!(!picker.start(8, || panic!("would launch a duplicate picker")));
        ready.set(true);
        assert_eq!(
            picker.poll(&context),
            Some((7, Some("destination.vwm".into())))
        );
        assert!(picker.poll(&context).is_none());
        assert!(!picker.is_open());
    }

    #[test]
    fn cancel_completes_and_a_discarded_action_ignores_a_late_path() {
        let context = egui::Context::default();
        let mut picker = Picker::default();
        assert!(picker.start(1, || Box::pin(std::future::ready(None))));
        assert_eq!(picker.poll(&context), Some((1, None)));
        assert!(picker.start(2, || Box::pin(std::future::ready(Some("stale".into())))));
        picker.discard_if(|action| *action == 2);
        assert!(!picker.start(3, || panic!("the old dialog is still open")));
        assert!(picker.poll(&context).is_none());
        assert!(!picker.is_open());
    }
}
