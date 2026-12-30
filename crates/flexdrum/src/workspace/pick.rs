//! File prompts: the one place the app asks the OS for paths. Each helper runs `then` on the
//! workspace with the answer, or does nothing when the dialog is cancelled. With the `ui-test`
//! feature, answers the harness queued stand in for the dialog.

use std::future::Future;
use std::path::{Path, PathBuf};

use gpui_kit::*;

use super::Workspace;

/// What a path prompt lets the user pick.
#[derive(Clone, Copy)]
pub(super) enum PickKind {
    Files,
    Folders,
    FilesOrFolders,
}

/// Whether one prompt can offer files and folders together. The dialogs of Windows and Linux show
/// one or the other, and [`PickKind::FilesOrFolders`] shows folders only there.
pub(super) fn mixes_files_and_folders(cx: &App) -> bool {
    // The UI scripts have no real dialog; this one stands for those of Windows and Linux.
    #[cfg(feature = "ui-test")]
    if std::env::var_os("FLEXDRUM_TEST_SPLIT_DIALOGS").is_some() {
        return false;
    }
    cx.can_select_mixed_files_and_dirs()
}

/// What one button that takes files and folders asks for: both, or where one prompt cannot offer
/// both, files. A second button, shown only there, asks for [`PickKind::Folders`].
pub(super) fn files_or_folders(cx: &App) -> PickKind {
    if mixes_files_and_folders(cx) {
        PickKind::FilesOrFolders
    } else {
        PickKind::Files
    }
}

/// Asks for one or more paths.
pub(super) fn pick_paths(
    cx: &mut Context<Workspace>,
    kind: PickKind,
    prompt: &str,
    then: impl FnOnce(&mut Workspace, Vec<PathBuf>, &mut Context<Workspace>) + 'static,
) {
    ask(cx, kind, true, prompt, then);
}

/// Asks for a single path.
pub(super) fn pick_path(
    cx: &mut Context<Workspace>,
    kind: PickKind,
    prompt: &str,
    then: impl FnOnce(&mut Workspace, PathBuf, &mut Context<Workspace>) + 'static,
) {
    ask(cx, kind, false, prompt, move |w, paths, cx| {
        if let Some(path) = paths.into_iter().next() {
            then(w, path, cx);
        }
    });
}

/// Asks where to save, starting in `dir` with `name` suggested.
pub(super) fn pick_new_path(
    cx: &mut Context<Workspace>,
    dir: &Path,
    name: Option<&str>,
    then: impl FnOnce(&mut Workspace, PathBuf, &mut Context<Workspace>) + 'static,
) {
    #[cfg(feature = "ui-test")]
    if let Some(answer) = queued::take(cx) {
        let path = answer.and_then(|p| p.into_iter().next());
        return deliver(cx, async move { path }, then);
    }
    let target = cx.prompt_for_new_path(dir, name);
    deliver(cx, async move { target.await.ok()?.ok()? }, then);
}

fn ask(
    cx: &mut Context<Workspace>,
    kind: PickKind,
    multiple: bool,
    prompt: &str,
    then: impl FnOnce(&mut Workspace, Vec<PathBuf>, &mut Context<Workspace>) + 'static,
) {
    #[cfg(feature = "ui-test")]
    if let Some(answer) = queued::take(cx) {
        return deliver(cx, async move { answer }, then);
    }
    let paths = cx.prompt_for_paths(PathPromptOptions {
        files: matches!(kind, PickKind::Files | PickKind::FilesOrFolders),
        directories: matches!(kind, PickKind::Folders | PickKind::FilesOrFolders),
        multiple,
        prompt: Some(prompt.to_owned().into()),
    });
    deliver(cx, async move { paths.await.ok()?.ok()? }, then);
}

fn deliver<T: 'static>(
    cx: &mut Context<Workspace>,
    answer: impl Future<Output = Option<T>> + 'static,
    then: impl FnOnce(&mut Workspace, T, &mut Context<Workspace>) + 'static,
) {
    cx.spawn(async move |this, cx| {
        if let Some(answer) = answer.await {
            let _ = this.update(cx, |w, cx| then(w, answer, cx));
        }
    })
    .detach();
}

#[cfg(feature = "ui-test")]
pub use queued::queue_answer;

#[cfg(feature = "ui-test")]
mod queued {
    use std::collections::VecDeque;
    use std::path::PathBuf;

    use gpui_kit::*;

    /// Answers for the next prompts, oldest first; `None` cancels.
    #[derive(Default)]
    struct Answers(VecDeque<Option<Vec<PathBuf>>>);

    impl Global for Answers {}

    /// Answers the next path prompt with `paths` (`None`: as if cancelled) instead of showing
    /// the dialog.
    pub fn queue_answer(cx: &mut App, paths: Option<Vec<PathBuf>>) {
        cx.default_global::<Answers>().0.push_back(paths);
    }

    pub(super) fn take(cx: &mut App) -> Option<Option<Vec<PathBuf>>> {
        cx.default_global::<Answers>().0.pop_front()
    }
}
