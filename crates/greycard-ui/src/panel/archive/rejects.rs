//! Remove rejects from an archive, on the window (notes §197, §216):
//! the Rejects menu's entry, one an archive; the sheet that lists the
//! rejects here with their copies there before anything is done; its
//! two buttons, the move into a rejects folder beside each copy (the
//! default, Enter's) and the delete from the archive (red, a click's
//! alone, the trash or permanent as §190 offers it); the card over the
//! run with its Cancel; and the queue of moves confirmed while the
//! archive did not answer, run when it answers again.
//!
//! What asks the disk is `crate::archive::rejects`'s, run off the
//! window's thread on part one's look and beat (`send`): the archive is
//! looked at first with the roots' 3 s look, and a run that answered
//! and then went quiet is set aside, holding its own archive alone.
//! Nothing under an archive is deleted except behind this sheet; the
//! queue only ever moves.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use greycard_library::Change;
use slint::{ComponentHandle, ModelRc, VecModel};

use super::{Running, frames_word, look_at, send, some_names, start_timer};
use crate::archive::rejects::{self as core, Deletes, Entry, Item, Look, Moves};
use crate::archive::{COPY_WAIT, Heard};
use crate::delete::{self, How, Offer, TRASH_SUPPORTED};
use crate::panel::browser::file_name;
use crate::roots::View;
use crate::worker::Worker;
use crate::{App, Shared, State, archive, tr};

/// The window's side of Remove rejects.
#[derive(Default)]
pub(crate) struct Rejects {
    /// What the sheet is over, while it is up or its look is out.
    asked: Option<Asked>,
    /// The sheet's look, once in.
    look: Option<Look>,
    /// What the sheet offered for the delete.
    offer: Option<Offer>,
    /// Numbers every look: one that lands under an older number is
    /// dropped.
    look_token: u64,
    /// The archives whose queue has been run since they last did not
    /// answer: a queue is run when its archive answers again, not at
    /// every pass over it.
    tried: HashSet<PathBuf>,
    /// The archives heard answering while another job held the card:
    /// their queue runs when it lands.
    due: Vec<PathBuf>,
    /// The runs set aside after the user had pressed Cancel, by number:
    /// what they did not reach was the user's to stop, and is not
    /// queued when they land late.
    canceled_by_hand: HashSet<u64>,
}

/// The sheet's question.
#[derive(Debug, Clone)]
struct Asked {
    archive: PathBuf,
    label: String,
    /// The open folder's rejects folder.
    dir: PathBuf,
}

/// What a run is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// The sheet's move.
    Move,
    /// The sheet's delete.
    Delete(How),
    /// The queue's moves, run when the archive answered.
    Queue,
}

/// What a run's job found.
pub(crate) enum Ran {
    /// The archive did not answer its look: nothing was done.
    NotAnswering,
    Moved(Moves),
    Deleted(Deletes),
}

/// What a run hands back: what it was, over what, and what it did.
pub(crate) struct Done {
    kind: Kind,
    archive: PathBuf,
    label: String,
    /// The rejects it was over, with the copies the sheet listed.
    items: Vec<Item>,
    ran: Ran,
    /// Said after what it did: the queue's malformed entries dropped.
    said: String,
}

fn copies_word(n: usize) -> String {
    tr!("{n} copy" | "{n} copies" % n)
}

fn names(names: &[String]) -> String {
    let paths: Vec<&Path> = names.iter().map(Path::new).collect();
    some_names(&paths)
}

/// The Rejects menu's entries: one an archive, by name.
pub(crate) fn show(st: &State, app: &App) {
    let roots = &st.views.library.roots;
    let items: Vec<slint::SharedString> = roots
        .archives()
        .iter()
        .map(|a| tr!("Remove rejects from {}...", roots.label(a)).into())
        .collect();
    app.set_archive_rejects_choices(ModelRc::new(VecModel::from(items)));
}

/// Remove rejects from the archive at `choice` asked for: what it is
/// over worked out here, from the window's state alone, and the look
/// sent off the window's thread. The sheet opens when the look lands.
pub(crate) fn ask(state: &Rc<Shared>, app: &App, choice: usize) {
    let mut st = state.borrow_mut();
    if st.archive.running.is_some() {
        app.set_status(tr!("a job on an archive is still under way").into());
        return;
    }
    let Some(archive) = st.views.library.roots.archives().get(choice).cloned() else {
        app.set_status(tr!("there is no archive: mark a root as one from its menu").into());
        return;
    };
    let label = st.views.library.roots.label(&archive);
    // One folder's rejects folder: the open folder's, or the one a
    // folder of the tree shows alone. A view over many folders has
    // many, and each is weighed against the archive on its own.
    let branch = match &st.views.view {
        View::Folder => None,
        View::Branch {
            folder,
            deep: false,
            ..
        } => Some(folder.clone()),
        _ => {
            app.set_status(
                tr!(
                    "Remove rejects works on one folder: pick one in the tree with With \
                     subfolders off"
                )
                .into(),
            );
            return;
        }
    };
    // The same folder §190's Delete rejects folder takes, in the
    // spelling the reads kept (no disk asked here: the open folder may
    // be on a share that hangs), without the `\\?\` Windows puts on a
    // canonical path, so the guard below and the look's own folder
    // compare with the index's paths.
    // The open folder with every frame moved out has no first frame
    // to say where it is; Recently opened still has it.
    let Some(open) = branch
        .or_else(|| super::open_folder(&st))
        .or_else(|| st.views.recent.open.clone())
    else {
        app.set_status(tr!("nothing is open").into());
        return;
    };
    let open = dunce::simplified(&open).to_path_buf();
    let dir = crate::cull::rejects_dir(&open);
    let on_archive = |p: &Path| p.starts_with(&archive);
    if on_archive(&open) || st.files.first().is_some_and(|f| on_archive(f)) {
        app.set_status(
            tr!(
                "the open folder is on {label}: its rejects folder is {label}'s own, and Delete \
                 rejects folder is the way to take it off",
                label = label
            )
            .into(),
        );
        return;
    }
    if st.archive.aside.iter().any(|(_, a)| *a == archive) {
        app.set_status(tr!("still waiting on {label}; try again shortly", label = label).into());
        return;
    }
    let r = &mut st.archive.rejects;
    r.look_token += 1;
    let token = r.look_token;
    r.asked = Some(Asked {
        archive: archive.clone(),
        label: label.clone(),
        dir: dir.clone(),
    });
    r.look = None;
    let index = st.views.index_path.clone();
    app.set_status(tr!("looking for the rejects on {label}...", label = label).into());
    let sent = send(
        app,
        "archive rejects look",
        COPY_WAIT,
        token,
        move |beat| {
            let answered = look_at(std::slice::from_ref(&archive), beat)[0];
            core::look(&dir, &archive, answered, index.as_deref(), beat)
        },
        land_look,
    );
    if !sent {
        st.archive.rejects.asked = None;
        app.set_status(tr!("the look at the archive could not be started").into());
    }
}

fn land_look(
    state: &Rc<Shared>,
    app: &App,
    _worker: &Rc<Worker>,
    token: u64,
    heard: Heard<Result<Look, String>>,
) {
    let mut st = state.borrow_mut();
    if token != st.archive.rejects.look_token {
        return;
    }
    let Some(asked) = st.archive.rejects.asked.clone() else {
        return;
    };
    match heard {
        Heard::Aside => {
            app.set_status(
                tr!(
                    "{} timed out after {} s; nothing was done",
                    asked.label,
                    COPY_WAIT.as_secs()
                )
                .into(),
            );
            close(&mut st, app);
        }
        Heard::Lost => {
            app.set_status(tr!("the look at the archive failed; the log has why").into());
            close(&mut st, app);
        }
        Heard::Done { late: true, .. } => {}
        Heard::Done {
            result: Err(why), ..
        } => {
            app.set_status(why.into());
            close(&mut st, app);
        }
        Heard::Done {
            result: Ok(look), ..
        } => {
            if look.rejects.is_empty() {
                app.set_status(
                    tr!(
                        "{} has no frames in it",
                        dunce::simplified(&look.dir).display()
                    )
                    .into(),
                );
                close(&mut st, app);
                return;
            }
            if !look.answered {
                st.archive.rejects.tried.remove(&asked.archive);
            }
            // The delete's offer, as §190 makes it: the trash, and the
            // permanent delete beside it when the trash has refused
            // files from one of these folders this session.
            let folders: HashSet<PathBuf> = look
                .with_copies()
                .flat_map(|r| r.found.copies.iter())
                .filter_map(|c| c.parent().map(Path::to_path_buf))
                .collect();
            let refused_here = folders.iter().any(|f| st.sheets.trash_refused.contains(f));
            let offer = delete::offer(TRASH_SUPPORTED, refused_here);
            fill(app, &asked, &look, offer);
            st.archive.rejects.look = Some(look);
            st.archive.rejects.offer = Some(offer);
            app.set_status("".into());
            app.set_archive_rejects_open(true);
        }
    }
}

fn close(st: &mut State, app: &App) {
    let r = &mut st.archive.rejects;
    r.asked = None;
    r.look = None;
    r.offer = None;
    app.set_archive_rejects_open(false);
    run_due(st, app);
}

/// The sheet's words for a look.
fn fill(app: &App, asked: &Asked, look: &Look, offer: Offer) {
    let label = &asked.label;
    let (n, bytes) = look.copies();
    let with: Vec<&core::Reject> = look.with_copies().collect();
    let mut lines = Vec::new();
    // The look in figures: the rejects here, their copies on the
    // archive, and what those take.
    app.set_archive_rejects_facts(crate::panel::tally(if n > 0 {
        vec![
            crate::panel::fact(
                with.len(),
                tr!("Reject here" | "Rejects here" % with.len()),
                false,
            ),
            crate::panel::fact(n, tr!("Copy in archive" | "Copies in archive" % n), false),
            crate::panel::fact(archive::size_words(bytes), String::new(), false),
        ]
    } else {
        Vec::new()
    }));
    let mut copies = Vec::new();
    if n > 0 {
        lines.push(tr!(
            "Backup copies of this folder's rejects on {label}:",
            label = label
        ));
        const SHOWN: usize = 8;
        let mut shown = 0;
        'all: for r in &with {
            for c in &r.found.copies {
                if shown == SHOWN {
                    lines.push(tr!("and {} more", n - SHOWN));
                    break 'all;
                }
                copies.push(crate::PathLine {
                    name: file_name(&r.frame).into(),
                    path: dunce::simplified(c).display().to_string().into(),
                });
                shown += 1;
            }
        }
    } else {
        lines.push(tr!(
            "The {n} reject in this folder has no backup copy on {label}."
                | "The {n} rejects in this folder have no backup copy on {label}."
                    % look.rejects.len(),
            label = label
        ));
        copies.push(crate::PathLine {
            name: "".into(),
            path: dunce::simplified(&asked.dir).display().to_string().into(),
        });
    }
    if !look.answered {
        lines.push(tr!(
            "{label} isn't reachable: moves will queue, deletes can't run.",
            label = label
        ));
    }
    let mut named = Vec::new();
    let none = look.none_found();
    // With no copy at all, the line above has said it of every one.
    if !none.is_empty() && n > 0 {
        named.push(tr!(
            "No copy found on {label}: {names}.",
            label = label,
            names = some_names(&none)
        ));
    }
    let unknown = look.not_known();
    if !unknown.is_empty() {
        named.push(tr!("Unverified, skipped: {}.", some_names(&unknown)));
    }
    let unreadable = look.unreadable();
    if !unreadable.is_empty() {
        let paths: Vec<&Path> = unreadable.iter().map(|(p, _)| *p).collect();
        named.push(tr!("Could not be read: {}.", some_names(&paths)));
    }
    let delete_note = match (offer.trash, offer.permanent) {
        (true, false) => tr!("Delete uses the trash."),
        (true, true) => {
            tr!(
                "The trash failed on {label} earlier; a permanent delete can't be undone.",
                label = label
            )
        }
        _ => tr!("No trash on {label}: deletes are permanent.", label = label),
    };
    let note = tr!(
        "Move puts them in a rejects folder on {label}. {delete_note}",
        label = label,
        delete_note = delete_note
    );
    app.set_archive_rejects_title(tr!("Remove rejects from {label}", label = label).into());
    app.set_archive_rejects_text(lines.join("\n").into());
    app.set_archive_rejects_copies(ModelRc::new(VecModel::from(copies)));
    app.set_archive_rejects_named(named.join("\n").into());
    app.set_archive_rejects_note(note.into());
    let some = n > 0;
    app.set_archive_rejects_move(
        if look.to_move() > 0 {
            tr!("Move to rejects on {label}", label = label)
        } else {
            String::new()
        }
        .into(),
    );
    let deletable = some && look.answered;
    let (trash, permanent) = match (deletable, offer.trash, offer.permanent) {
        (false, _, _) => (String::new(), String::new()),
        (true, true, false) => (tr!("Delete from {label}", label = label), String::new()),
        (true, true, true) => (
            tr!("Delete from {label} (to the trash)", label = label),
            tr!("Delete from {label} permanently", label = label),
        ),
        (true, false, _) => (
            String::new(),
            tr!("Delete from {label} permanently", label = label),
        ),
    };
    app.set_archive_rejects_trash(trash.into());
    app.set_archive_rejects_permanent(permanent.into());
}

/// The sheet's answer: 0 no, 1 move, 2 delete to the trash, 3 delete
/// permanently. An answer the sheet did not offer is a no.
pub(crate) fn answered(state: &Rc<Shared>, app: &App, answer: i32) {
    let mut st = state.borrow_mut();
    if answer != 0
        && let Some(asked) = &st.archive.rejects.asked
        && (st.archive.running.is_some()
            || st.archive.aside.iter().any(|(_, a)| *a == asked.archive))
    {
        app.set_status(
            tr!("nothing done: another job on an archive is under way; ask again once it is done")
                .into(),
        );
        close(&mut st, app);
        return;
    }
    let r = &mut st.archive.rejects;
    r.look_token += 1;
    let (asked, look, offer) = (r.asked.take(), r.look.take(), r.offer.take());
    app.set_archive_rejects_open(false);
    let (Some(asked), Some(look), Some(offer)) = (asked, look, offer) else {
        run_due(&mut st, app);
        return;
    };
    let items = look.items();
    // What the sheet offered, and nothing else: no delete from a look
    // the archive did not answer, no move with nothing to move.
    let kind = match answer {
        1 if look.to_move() > 0 => Some(Kind::Move),
        2 if offer.trash && look.answered => Some(Kind::Delete(How::Trash)),
        3 if offer.permanent && look.answered => Some(Kind::Delete(How::Permanent)),
        _ => None,
    };
    if matches!(answer, 2 | 3) && !look.answered {
        app.set_status(tr!("not deleted: {} isn't reachable", asked.label).into());
        run_due(&mut st, app);
        return;
    }
    let Some(kind) = kind.filter(|_| !items.is_empty()) else {
        run_due(&mut st, app);
        return;
    };
    if !st.window.deletes_allowed {
        tracing::info!("nothing done: a capture, an export or a timing run never moves or deletes");
        app.set_status(
            tr!("nothing done: a capture, an export or a timing run never moves or deletes").into(),
        );
        return;
    }
    start(
        &mut st,
        app,
        kind,
        asked.archive,
        asked.label,
        items,
        String::new(),
    );
}

/// A run sent off, its card up.
fn start(
    st: &mut State,
    app: &App,
    kind: Kind,
    archive: PathBuf,
    label: String,
    items: Vec<Item>,
    said: String,
) {
    st.archive.run_token += 1;
    let token = st.archive.run_token;
    let cancel = Arc::new(AtomicBool::new(false));
    let count = Arc::new(AtomicU64::new(0));
    let doing = match kind {
        Kind::Move | Kind::Queue => super::Doing::MoveRejects,
        Kind::Delete(_) => super::Doing::DeleteRejects,
    };
    st.archive.running = Some(Running {
        cancel: cancel.clone(),
        bytes: count.clone(),
        total: items.len() as u64,
        doing,
        by_files: true,
        label: label.clone(),
        token,
        archive: archive.clone(),
    });
    tracing::info!(
        "archive: {} {} ({kind:?}), {}",
        doing.log(),
        label,
        frames_word(items.len())
    );
    app.set_archive_fraction(0.0);
    app.set_archive_line(
        match doing {
            super::Doing::DeleteRejects => {
                tr!("deleting the rejects from {label}...", label = label)
            }
            _ => tr!("moving the rejects on {label}...", label = label),
        }
        .into(),
    );
    app.set_archive_running(true);
    let index = st.views.index_path.clone();
    let sent = send(
        app,
        "archive rejects",
        COPY_WAIT,
        token,
        move |beat| {
            let answered = look_at(std::slice::from_ref(&archive), beat)[0];
            let ran = if !answered {
                Ran::NotAnswering
            } else {
                let hooks = archive::Hooks::new(&**beat, &cancel, &count);
                match kind {
                    Kind::Move | Kind::Queue => Ran::Moved(core::run_moves(
                        &archive,
                        &items,
                        index.as_deref(),
                        &hooks,
                        beat,
                    )),
                    Kind::Delete(how) => Ran::Deleted(core::run_deletes(
                        &archive,
                        &items,
                        index.as_deref(),
                        how,
                        crate::panel::delete::system_trash,
                        &hooks,
                        beat,
                    )),
                }
            };
            Done {
                kind,
                archive,
                label,
                items,
                ran,
                said,
            }
        },
        land_run,
    );
    if !sent {
        st.archive.running = None;
        app.set_archive_running(false);
        app.set_status(tr!("the job could not be started; nothing was done").into());
        return;
    }
    start_timer(st, app);
}

/// A run landed, or went quiet: said, the queue kept, the folders
/// handed to the indexer, and a queue that waited on it run.
fn land_run(state: &Rc<Shared>, app: &App, _worker: &Rc<Worker>, token: u64, heard: Heard<Done>) {
    let mut st = state.borrow_mut();
    let ours = st
        .archive
        .running
        .as_ref()
        .is_some_and(|r| r.token == token);
    match heard {
        Heard::Aside => {
            if !ours {
                return;
            }
            if let Some(r) = st.archive.running.take() {
                // It goes on alone: the frame it is on, and no more. No
                // other job on that archive starts until it lands.
                if r.cancel.swap(true, Ordering::SeqCst) {
                    st.archive.rejects.canceled_by_hand.insert(token);
                }
                st.archive.aside.push((token, r.archive.clone()));
                // Its queue, if it was one, is not done: the next answer
                // tries it again.
                st.archive.rejects.tried.remove(&r.archive);
                st.archive.timer.stop();
                app.set_archive_running(false);
                app.set_status(
                    tr!(
                        "{} timed out after {} s; stopping after this frame",
                        r.label,
                        COPY_WAIT.as_secs()
                    )
                    .into(),
                );
            }
        }
        Heard::Lost => {
            let mut archive = None;
            if ours {
                archive = st.archive.running.take().map(|r| r.archive);
                st.archive.timer.stop();
                app.set_archive_running(false);
            }
            if let Some(i) = st.archive.aside.iter().position(|(t, _)| *t == token) {
                archive = Some(st.archive.aside.remove(i).1);
            }
            if let Some(a) = archive {
                st.archive.rejects.tried.remove(&a);
            }
            st.archive.rejects.canceled_by_hand.remove(&token);
            tracing::error!("archive: the rejects' job ended without a report");
            app.set_status(tr!("the rejects' job stopped without a report; see the log").into());
            run_due(&mut st, app);
        }
        Heard::Done { result, late } => {
            if ours {
                st.archive.running = None;
                st.archive.timer.stop();
                app.set_archive_running(false);
            }
            st.archive.aside.retain(|(t, _)| *t != token);
            // The frames a late run did not reach are queued only when
            // the archive's silence stopped it, not the user's Cancel.
            let by_hand = st.archive.rejects.canceled_by_hand.remove(&token);
            let mut words = landed(&mut st, result, late && !by_hand);
            if late {
                words = tr!("the timed-out job finished: {words}", words = words);
            }
            tracing::info!("archive: {words}");
            app.set_status(words.into());
            run_due(&mut st, app);
        }
    }
}

/// What a run did, taken in: the queue written, the rows and folders
/// handed to the indexer, a refusal of the trash remembered; its words.
fn landed(st: &mut State, done: Done, late: bool) -> String {
    let Done {
        kind,
        archive,
        label,
        items,
        ran,
        said,
    } = done;
    let entries: Vec<Entry> = items.into_iter().map(|i| i.entry).collect();
    let words = landed_words(st, kind, archive, label, entries, ran, late);
    format!("{words}{said}")
}

/// `entries` added to `archive`'s queue; what was dropped from it said.
fn enqueue(st: &State, archive: &Path, entries: &[Entry]) -> Result<String, String> {
    let Some(file) = st.views.library.file.as_deref().map(core::queue_path) else {
        return Err(tr!("there is no library to keep the queue beside"));
    };
    core::edit_queue(&file, |q| core::enqueue(q, archive, entries))
        .map(|(read, ())| dropped_words(&read.dropped))
        .map_err(|e| {
            tracing::warn!("archive: {}: {e}", file.display());
            e.to_string()
        })
}

fn landed_words(
    st: &mut State,
    kind: Kind,
    archive: PathBuf,
    label: String,
    entries: Vec<Entry>,
    ran: Ran,
    late: bool,
) -> String {
    match (kind, ran) {
        (Kind::Move, Ran::NotAnswering) => {
            st.archive.rejects.tried.remove(&archive);
            match enqueue(st, &archive, &entries) {
                Ok(dropped) => tr!(
                    "{label} isn't reachable; the move of {n} reject is queued until it's back{dropped}"
                        | "{label} isn't reachable; the move of {n} rejects is queued until it's back{dropped}"
                            % entries.len(),
                    label = label,
                    dropped = dropped
                ),
                Err(e) => tr!(
                    "{label} isn't reachable, and the move couldn't be queued: {e}",
                    label = label,
                    e = e
                ),
            }
        }
        (Kind::Delete(_), Ran::NotAnswering) => {
            st.archive.rejects.tried.remove(&archive);
            tr!(
                "not deleted: {label} isn't reachable; try again when it's back",
                label = label
            )
        }
        (Kind::Queue, Ran::NotAnswering) => {
            st.archive.rejects.tried.remove(&archive);
            tr!(
                "{label} isn't reachable after all; its queued moves wait",
                label = label
            )
        }
        (_, Ran::Moved(moves)) => {
            hand_folders(st, &moves.folders);
            let mut words = moves_words(&moves, &label);
            if kind == Kind::Move && late && !moves.canceled.is_empty() {
                // Set aside, the sheet's move was told to stop by the
                // archive's silence, not the user: the frames it did not
                // reach were confirmed while the archive did not answer,
                // and are queued (§197).
                st.archive.rejects.tried.remove(&archive);
                match enqueue(st, &archive, &moves.canceled) {
                    Ok(dropped) => words.push_str(&tr!(
                        "; the {n} frame not reached are queued until {label} is back{dropped}"
                            | "; the {n} frames not reached are queued until {label} is back{dropped}"
                            % moves.canceled.len(),
                        label = label,
                        dropped = dropped
                    )),
                    Err(e) => words.push_str(&tr!(
                        "; the {n} frame not reached could not be queued: {e}"
                            | "; the {n} frames not reached could not be queued: {e}"
                            % moves.canceled.len(),
                        e = e
                    )),
                }
            }
            if kind != Kind::Queue {
                return words;
            }
            // A queue run the user canceled holds: what it did not reach
            // waits for the archive's next return or the next launch,
            // not the next pass. (Set aside or lost, it is tried again:
            // `land_run`.)
            // The queue: what was done taken out of it, the rest left and
            // named.
            let Some(file) = st.views.library.file.as_deref().map(core::queue_path) else {
                return words;
            };
            let edited = core::edit_queue(&file, |q| core::dequeue(q, &archive, &moves.done));
            let mut words = tr!(
                "{label} is back; queued moves ran: {words}",
                label = label,
                words = words
            );
            match edited {
                Ok((read, ())) => words.push_str(&dropped_words(&read.dropped)),
                Err(e) => {
                    tracing::warn!("archive: {}: {e}", file.display());
                    words.push_str(&tr!("; the queue could not be written: {e}", e = e));
                }
            }
            let left: Vec<String> = moves
                .left
                .iter()
                .map(|(e, _)| e.name.clone())
                .chain(moves.canceled.iter().map(|e| e.name.clone()))
                .collect();
            if !left.is_empty() {
                words.push_str(&tr!(
                    "; left in the queue: {}{}",
                    names(&left),
                    moves
                        .left
                        .first()
                        .map(|(_, why)| format!(" ({why})"))
                        .unwrap_or_default()
                ));
            }
            words
        }
        (_, Ran::Deleted(deletes)) => {
            for frame in &deletes.deleted.frames {
                crate::panel::saves::forget_path(st, frame);
            }
            if let Some(indexer) = &st.views.index {
                indexer.forget(deletes.deleted.frames.clone());
            }
            if let Some(r) = &deletes.deleted.trash_refused
                && let Some(dir) = r.frame.parent()
            {
                st.sheets.trash_refused.insert(dir.to_path_buf());
            }
            for (f, why) in deletes.refused.iter().chain(&deletes.deleted.failed) {
                tracing::warn!("{}: not deleted: {why}", f.display());
            }
            hand_folders(st, &deletes.folders);
            let how = match kind {
                Kind::Delete(how) => how,
                _ => How::Permanent,
            };
            deletes_words(&deletes, how, &label)
        }
    }
}

/// The folders a run touched, passed over now rather than at the next
/// poll.
fn hand_folders(st: &State, folders: &[PathBuf]) {
    if let Some(indexer) = &st.views.index
        && !folders.is_empty()
    {
        indexer
            .asker()
            .changes(folders.iter().cloned().map(Change::Folder).collect());
    }
}

fn dropped_words(dropped: &[String]) -> String {
    match dropped {
        [] => String::new(),
        [one] => tr!(
            "; dropped from the archive queue as malformed: {one}",
            one = one
        ),
        many => tr!(
            "; dropped from the archive queue as malformed: {n} entry ({first}; the log has the rest)"
                | "; dropped from the archive queue as malformed: {n} entries ({first}; the log has the rest)"
                    % many.len(),
            first = many[0]
        ),
    }
}

/// What a run of the moves did, in a line.
pub(crate) fn moves_words(m: &Moves, label: &str) -> String {
    let mut parts = Vec::new();
    if m.moved.is_empty() {
        parts.push(tr!("nothing was moved on {label}", label = label));
    } else {
        let mut first = tr!(
            "moved {copies} on {label} into a rejects folder beside each",
            copies = copies_word(m.moved.len()),
            label = label
        );
        if m.sidecars > 0 {
            first.push_str(&tr!(
                ", {n} sidecar with them" | ", {n} sidecars with them" % m.sidecars
            ));
        }
        parts.push(first);
    }
    if m.already > 0 {
        parts.push(tr!(
            "{} in a rejects folder there already",
            copies_word(m.already)
        ));
    }
    if let Some((_, why)) = m.left.first() {
        let left: Vec<String> = m.left.iter().map(|(e, _)| e.name.clone()).collect();
        parts.push(tr!("left: {} ({why})", names(&left), why = why));
    }
    if !m.not_known.is_empty() {
        parts.push(tr!("a copy not known, left alone: {}", names(&m.not_known)));
    }
    if !m.canceled.is_empty() {
        parts.push(tr!("canceled, {n} frame not reached"
            | "canceled, {n} frames not reached" % m.canceled.len()));
    }
    parts.join("; ")
}

/// What a run of the deletes did, in a line: §190's words, saying it
/// was the archive.
pub(crate) fn deletes_words(d: &Deletes, how: How, label: &str) -> String {
    let mut words = tr!(
        "on {label}, {summary}",
        label = label,
        summary = delete::summary(&d.deleted, how, &d.refused)
    );
    if !d.not_found.is_empty() {
        words.push_str(&tr!("; no copy found there: {}", names(&d.not_found)));
    }
    if !d.not_known.is_empty() {
        words.push_str(&tr!(
            "; a copy not known, left alone: {}",
            names(&d.not_known)
        ));
    }
    if d.canceled > 0 {
        let why = if d.deleted.trash_refused.is_some() {
            tr!("after the refusal")
        } else {
            tr!("canceled,")
        };
        words.push_str(&tr!(
            "; {why} {n} frame not reached" | "; {why} {n} frames not reached" % d.canceled,
            why = why
        ));
    }
    words
}

/// Whether `archive` answered a look made for something else (the
/// launch's, the poll's, a view's read, a pass over it): when it did
/// and its queue has not been run since it last did not, the queue is
/// run; when it did not, its queue is due again for the next answer.
pub(crate) fn heard_from(st: &mut State, app: &App, archive: &Path, answered: bool) {
    if !st.views.library.roots.is_archive(archive) {
        return;
    }
    if !answered {
        st.archive.rejects.tried.remove(archive);
        return;
    }
    if st.archive.rejects.tried.contains(archive) {
        return;
    }
    run_queue(st, app, archive);
}

/// The archives the roots' look found, one way or the other: those in
/// `offline` did not answer, the rest did. For a look over every root.
pub(crate) fn heard_over(st: &mut State, app: &App, offline: &HashSet<PathBuf>) {
    let archives = st.views.library.roots.archives().to_vec();
    for a in archives {
        let answered = !offline.contains(&a);
        heard_from(st, app, &a, answered);
    }
}

/// The queue at the launch's look, before there is a window to run it
/// on: the archives that answered are due, those that did not are not
/// tried.
pub(crate) fn heard_at_launch(st: &mut State, offline: &HashSet<PathBuf>) {
    let archives = st.views.library.roots.archives().to_vec();
    for a in archives {
        if offline.contains(&a) {
            st.archive.rejects.tried.remove(&a);
        } else if !st.archive.rejects.due.contains(&a) {
            st.archive.rejects.due.push(a);
        }
    }
}

/// The queues heard due while the card was held, run now.
pub(crate) fn run_due(st: &mut State, app: &App) {
    if st.archive.running.is_some() {
        return;
    }
    // The first starts; the rest find the card held and are due again.
    for a in std::mem::take(&mut st.archive.rejects.due) {
        heard_from(st, app, &a, true);
    }
}

/// `archive`'s queue read and run: the malformed entries dropped and
/// said, then its moves through the same path as the sheet's, the
/// archive looked at again first. Waits for a job under way, or one set
/// aside on that archive. Never in a run nobody is at.
fn run_queue(st: &mut State, app: &App, archive: &Path) {
    if !st.window.deletes_allowed {
        return;
    }
    let Some(file) = st.views.library.file.as_deref().map(core::queue_path) else {
        return;
    };
    let sheet_up = st.archive.asked.is_some() || st.archive.rejects.asked.is_some();
    if sheet_up
        || st.archive.running.is_some()
        || st.archive.aside.iter().any(|(_, a)| a == archive)
    {
        if !st.archive.rejects.due.iter().any(|a| a == archive) {
            st.archive.rejects.due.push(archive.to_path_buf());
        }
        return;
    }
    let read = match core::read_queue(&file) {
        Ok(read) => read,
        Err(e) => {
            tracing::warn!("archive: {}: {e}", file.display());
            return;
        }
    };
    if !read.dropped.is_empty() {
        for d in &read.dropped {
            tracing::warn!("archive: {}: dropped {d}", file.display());
        }
        if let Err(e) = core::write_queue(&file, &read.queue) {
            tracing::warn!("archive: {}: {e}", file.display());
        }
        app.set_status(dropped_words(&read.dropped).trim_start_matches("; ").into());
    }
    st.archive.rejects.tried.insert(archive.to_path_buf());
    let entries: Vec<Item> = read
        .queue
        .into_iter()
        .filter(|q| q.archive == archive)
        .flat_map(|q| q.frames)
        .map(Item::queued)
        .collect();
    if entries.is_empty() {
        return;
    }
    let label = st.views.library.roots.label(archive);
    app.set_status(
        tr!(
            "{label} is back: moving its {n} reject queued..."
                | "{label} is back: moving its {n} rejects queued..." % entries.len(),
            label = label
        )
        .into(),
    );
    start(
        st,
        app,
        Kind::Queue,
        archive.to_path_buf(),
        label,
        entries,
        dropped_words(&read.dropped),
    );
}

pub(crate) fn install(app: &App, state: &Rc<Shared>) {
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_archive_rejects_asked(move |i| {
            if let Some(app) = app_weak.upgrade() {
                ask(&state, &app, i.max(0) as usize);
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_archive_rejects_answered(move |a| {
            if let Some(app) = app_weak.upgrade() {
                answered(&state, &app, a);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::super::tests::{ASIDE_NEXT, SENT, WAITS, land_sent};
    use super::*;
    use crate::testing::{press, state_for, window};
    use greycard_edit::{Placement, SIDECAR_FOLDER, Sidecar};
    use greycard_library::fixture::{A7, R5, R6, write_frame};
    use slint::Model;
    use slint::platform::Key;

    fn scratch(what: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "greycard-ui-archive-rejects-{what}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dunce::canonicalize(&dir).unwrap()
    }

    fn index(db: &Path, roots: &[&Path]) {
        let mut lib = greycard_library::Library::open(db).unwrap();
        for r in roots {
            lib.index_tree(r, &mut |_| {}).unwrap();
        }
    }

    /// A copy of `from` at `to` with its time kept, as a backup makes.
    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(from, to).unwrap();
        let t = std::fs::metadata(from).unwrap().modified().unwrap();
        std::fs::File::options()
            .write(true)
            .open(to)
            .unwrap()
            .set_modified(t)
            .unwrap();
    }

    /// A shoot of two frames culled here, its rejects folder holding a
    /// and b; on the archive `nas`, under a folder of its own, a's copy
    /// with its `.gcd` beside and b's with its `.gcd` under the hidden
    /// folder. The window open on the shoot, `nas` an archive.
    struct Culled {
        dir: PathBuf,
        nas: PathBuf,
        rejects: PathBuf,
        there: PathBuf,
        app: App,
        state: Rc<Shared>,
        worker: Rc<Worker>,
    }

    fn culled(what: &str) -> Culled {
        static SEED: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(500);
        let seed = || SEED.fetch_add(1, Ordering::Relaxed);
        let dir = scratch(what);
        let (local, nas) = (dir.join("local"), dir.join("nas"));
        let shoot = local.join("shoot");
        let rejects = crate::cull::rejects_dir(&shoot);
        std::fs::create_dir_all(&rejects).unwrap();
        let files: Vec<PathBuf> = ["x.tif", "y.tif"].iter().map(|n| shoot.join(n)).collect();
        write_frame(&files[0], &R5, seed());
        write_frame(&files[1], &R6, seed());
        write_frame(&rejects.join("a.tif"), &A7, seed());
        write_frame(&rejects.join("b.tif"), &R5, seed());
        let there = nas.join("clients").join("shoot");
        copy(&rejects.join("a.tif"), &there.join("a.tif"));
        copy(&rejects.join("b.tif"), &there.join("b.tif"));
        let mut s = Sidecar::default();
        s.meta.rating = 1;
        s.save_unchecked(&there.join("a.tif"), Placement::Beside)
            .unwrap();
        s.save_unchecked(&there.join("b.tif"), Placement::Folder)
            .unwrap();
        let db = dir.join("library.sqlite");
        index(&db, &[&local, &nas]);
        let app = window(files.len());
        let (state, worker) = state_for(&app, files);
        {
            let mut st = state.borrow_mut();
            st.window.deletes_allowed = true;
            st.current = Some(0);
            st.views.index_path = Some(db.clone());
            st.views.index_reader = Some(greycard_library::Library::open_read_only(&db).unwrap());
            let file = dir.join("roots.json");
            let mut roots = greycard_library::Roots::default();
            roots.add(&local).unwrap();
            roots.add(&nas).unwrap();
            roots.set_archive(&nas, true);
            roots.save(&file).unwrap();
            st.views.library.roots = roots;
            st.views.library.file = Some(file);
            crate::panel::browser::rebuild_browser(&mut st, &app);
            super::super::show(&st, &app);
        }
        Culled {
            dir,
            nas,
            rejects,
            there,
            app,
            state,
            worker,
        }
    }

    impl Culled {
        fn land(&self) -> usize {
            land_sent(&self.state, &self.app, &self.worker)
        }

        /// The sheet asked for and its look landed.
        fn sheet(&self) {
            self.app.invoke_archive_rejects_asked(0);
            assert!(!self.app.get_archive_rejects_open(), "not until the look");
            assert_eq!(self.land(), 1);
            assert!(
                self.app.get_archive_rejects_open(),
                "{}",
                self.app.get_status()
            );
        }

        fn queue(&self) -> PathBuf {
            core::queue_path(&self.dir.join("roots.json"))
        }

        /// The archive gone, as a share that does not answer: its rows
        /// are as the index has them.
        fn unplug(&self) {
            greycard_core::testing::rename_retry(&self.nas, self.dir.join("nas-away"));
        }

        fn plug(&self) {
            greycard_core::testing::rename_retry(self.dir.join("nas-away"), &self.nas);
        }

        fn done(self) {
            crate::testing::remove_scratch(self.state, &self.dir);
        }
    }

    #[test]
    fn the_sheet_lists_the_rejects_with_their_copies_and_moves_them() {
        let c = culled("move");
        assert_eq!(
            c.app
                .get_archive_rejects_choices()
                .iter()
                .collect::<Vec<_>>(),
            ["Remove rejects from nas..."]
        );
        c.sheet();
        assert_eq!(c.app.get_archive_rejects_title(), "Remove rejects from nas");
        let figures = crate::panel::told(&c.app.get_archive_rejects_facts());
        assert!(
            figures.starts_with("2 Rejects here, 2 Copies in archive, "),
            "{figures}"
        );
        assert_eq!(
            c.app.get_archive_rejects_text(),
            "Backup copies of this folder's rejects on nas:"
        );
        let there = c.there.join("a.tif").display().to_string();
        assert!(
            c.app
                .get_archive_rejects_copies()
                .iter()
                .any(|l| l.name == "a.tif" && l.path == there.as_str())
        );
        assert_eq!(c.app.get_archive_rejects_move(), "Move to rejects on nas");
        assert_eq!(c.app.get_archive_rejects_trash(), "Delete from nas");
        assert_eq!(c.app.get_archive_rejects_permanent(), "");
        assert!(c.app.get_archive_rejects_note().contains("trash"));

        // Enter is the move.
        press(&c.app, Key::Return);
        assert!(!c.app.get_archive_rejects_open());
        assert!(c.app.get_archive_running(), "the card is up");
        assert_eq!(c.land(), 1);
        assert!(!c.app.get_archive_running());
        let out = crate::cull::rejects_dir(&c.there);
        assert!(out.join("a.tif").is_file() && out.join("a.tif.gcd").is_file());
        assert!(out.join("b.tif").is_file());
        assert!(out.join(SIDECAR_FOLDER).join("b.tif.gcd").is_file());
        assert!(!c.there.join("a.tif").exists() && !c.there.join("b.tif").exists());
        // The rejects here untouched, nothing queued.
        assert!(c.rejects.join("a.tif").is_file() && c.rejects.join("b.tif").is_file());
        assert!(!c.queue().exists());
        assert_eq!(
            c.app.get_status(),
            "moved 2 copies on nas into a rejects folder beside each, 2 sidecars with them"
        );
        c.done();
    }

    #[test]
    fn the_delete_is_a_click_offering_the_trash_or_permanent_as_190_does() {
        let c = culled("delete");
        // An answer the sheet did not offer is a no: the permanent
        // delete while only the trash is offered.
        c.sheet();
        c.app.invoke_archive_rejects_answered(3);
        assert_eq!(c.land(), 0);
        assert!(c.there.join("a.tif").is_file());
        // The trash refused these folders earlier: both offered.
        c.state
            .borrow_mut()
            .sheets
            .trash_refused
            .insert(c.there.clone());
        c.sheet();
        assert_eq!(
            c.app.get_archive_rejects_trash(),
            "Delete from nas (to the trash)"
        );
        assert_eq!(
            c.app.get_archive_rejects_permanent(),
            "Delete from nas permanently"
        );
        assert!(c.app.get_archive_rejects_note().contains("trash failed"));
        c.app.invoke_archive_rejects_answered(3);
        assert_eq!(c.land(), 1);
        assert!(!c.there.join("a.tif").exists() && !c.there.join("a.tif.gcd").exists());
        assert!(!c.there.join("b.tif").exists());
        assert!(!c.there.join(SIDECAR_FOLDER).join("b.tif.gcd").exists());
        assert!(c.rejects.join("a.tif").is_file(), "the rejects here stay");
        let status = c.app.get_status();
        assert!(
            status.starts_with("on nas, deleted permanently: 2 frames and 2 sidecars"),
            "{status}"
        );
        assert!(!c.queue().exists(), "a delete is never queued");
        c.done();
    }

    /// The move confirmed while the archive does not answer is queued;
    /// a delete is refused and never queued; the queue runs when the
    /// archive answers, through the same path, and what cannot be done
    /// is left and named.
    #[test]
    fn offline_a_move_is_queued_and_run_when_the_archive_answers() {
        let c = culled("queue");
        c.unplug();
        c.sheet();
        let figures = crate::panel::told(&c.app.get_archive_rejects_facts());
        assert!(
            figures.starts_with("2 Rejects here, 2 Copies in archive, "),
            "{figures}"
        );
        let text = c.app.get_archive_rejects_text();
        assert!(text.contains("nas isn't reachable"), "{text}");

        // No delete is offered from a look the archive did not answer,
        // and one asked for anyway is refused and not queued.
        assert_eq!(c.app.get_archive_rejects_trash(), "");
        assert_eq!(c.app.get_archive_rejects_permanent(), "");
        c.app.invoke_archive_rejects_answered(2);
        assert_eq!(c.land(), 0);
        assert!(
            c.app
                .get_status()
                .starts_with("not deleted: nas isn't reachable"),
            "{}",
            c.app.get_status()
        );
        // Offered while it answered, confirmed once it no longer does:
        // the run's own look refuses it. (The trash is never reached:
        // the archive's look comes first.)
        c.plug();
        c.sheet();
        assert_eq!(c.app.get_archive_rejects_trash(), "Delete from nas");
        c.unplug();
        c.app.invoke_archive_rejects_answered(2);
        assert_eq!(c.land(), 1);
        assert!(
            c.app
                .get_status()
                .starts_with("not deleted: nas isn't reachable"),
            "{}",
            c.app.get_status()
        );
        assert!(!c.queue().exists());

        // The move, queued.
        c.sheet();
        c.app.invoke_archive_rejects_answered(1);
        assert_eq!(c.land(), 1);
        let status = c.app.get_status();
        assert!(
            status.starts_with("nas isn't reachable; the move of 2 rejects is queued"),
            "{status}"
        );
        let read = core::read_queue(&c.queue()).unwrap();
        assert_eq!(read.queue.len(), 1);
        assert_eq!(read.queue[0].archive, c.nas);
        assert_eq!(read.queue[0].frames.len(), 2);
        assert_eq!(read.queue[0].frames[0].name, "a.tif");

        // Heard not answering again, by a pass skipped: nothing runs.
        heard_from(&mut c.state.borrow_mut(), &c.app, &c.nas, false);
        assert_eq!(c.land(), 0);

        // Meanwhile a's reject leaves the folder here (it still runs),
        // an entry that cannot be done joins the queue, and a malformed
        // one.
        std::fs::remove_file(c.rejects.join("a.tif")).unwrap();
        let text = std::fs::read_to_string(c.queue()).unwrap().replacen(
            "\"frames\": [",
            "\"frames\": [{\"hash\": \"0000\", \"name\": \"gone.tif\", \"size\": 7}, \
             {\"name\": \"broken.tif\"},",
            1,
        );
        std::fs::write(c.queue(), text).unwrap();

        // The archive answers (the poll's pass over it): the queue runs.
        c.plug();
        heard_from(&mut c.state.borrow_mut(), &c.app, &c.nas, true);
        assert!(c.app.get_archive_running());
        assert_eq!(c.land(), 1);
        let out = crate::cull::rejects_dir(&c.there);
        assert!(out.join("a.tif").is_file() && out.join("b.tif").is_file());
        let status = c.app.get_status();
        assert!(
            status.starts_with("nas is back; queued moves ran: moved 2 copies on nas"),
            "{status}"
        );
        assert!(status.contains("left in the queue: gone.tif"), "{status}");
        assert!(
            status.contains("dropped from the archive queue"),
            "{status}"
        );
        let read = core::read_queue(&c.queue()).unwrap();
        assert!(read.dropped.is_empty(), "the malformed entry is gone");
        assert_eq!(read.queue[0].frames.len(), 1);
        assert_eq!(read.queue[0].frames[0].name, "gone.tif");

        // Heard again without going away: not run again.
        heard_from(&mut c.state.borrow_mut(), &c.app, &c.nas, true);
        assert_eq!(c.land(), 0);
        c.done();
    }

    /// The archive's chip clicked: the view's look at every root finds
    /// it answering, and its queue runs.
    #[test]
    fn the_chip_clicked_runs_the_queue_when_the_archive_answers() {
        let c = culled("chip");
        c.unplug();
        c.sheet();
        c.app.invoke_archive_rejects_answered(1);
        c.land();
        assert!(c.queue().is_file());
        c.plug();
        crate::roots::open_view(
            &c.state,
            &c.app,
            &c.worker,
            View::Roots(Some(c.nas.clone())),
        );
        crate::roots::land_sent(&c.state, &c.app, &c.worker);
        assert_eq!(c.land(), 1, "the queue's run");
        assert!(crate::cull::rejects_dir(&c.there).join("a.tif").is_file());
        assert!(!c.queue().exists(), "done, and the queue emptied");
        c.done();
    }

    /// Queue a move of both rejects' copies with the archive away, and
    /// bring it back: the queue is due.
    fn queued(c: &Culled) {
        c.unplug();
        c.sheet();
        c.app.invoke_archive_rejects_answered(1);
        assert_eq!(c.land(), 1);
        assert!(c.queue().is_file());
        c.plug();
    }

    /// The launch's look found the archive answering: the queue is due,
    /// and runs once the window has it (`send_build`'s landing). A run
    /// nobody is at never runs it; nor does one while a sheet is up,
    /// which it waits for.
    #[test]
    fn the_launch_runs_the_queue_but_not_in_a_capture_nor_under_a_sheet() {
        let c = culled("launch");
        queued(&c);
        // A capture: nothing moves.
        c.state.borrow_mut().window.deletes_allowed = false;
        heard_at_launch(&mut c.state.borrow_mut(), &HashSet::new());
        run_due(&mut c.state.borrow_mut(), &c.app);
        assert_eq!(c.land(), 0);
        assert!(c.there.join("a.tif").is_file());
        c.state.borrow_mut().window.deletes_allowed = true;
        // The sheet up: the queue waits for it, and runs when it closes.
        c.sheet();
        heard_at_launch(&mut c.state.borrow_mut(), &HashSet::new());
        run_due(&mut c.state.borrow_mut(), &c.app);
        assert!(!c.app.get_archive_running());
        c.app.invoke_archive_rejects_answered(0);
        assert!(c.app.get_archive_running(), "{}", c.app.get_status());
        assert_eq!(c.land(), 1);
        assert!(crate::cull::rejects_dir(&c.there).join("a.tif").is_file());
        assert!(!c.queue().exists());
        c.done();
    }

    /// A queue run under way holds the card: the archive heard
    /// answering waits for an open Back up sheet, and a run that began
    /// anyway is not overtaken by that sheet's confirm.
    #[test]
    fn a_queue_run_under_way_is_not_overtaken_by_a_backup() {
        let c = culled("overtaken");
        queued(&c);
        c.app.invoke_archive_header_pressed(0);
        assert_eq!(c.land(), 1);
        assert!(c.app.get_archive_open());
        heard_from(&mut c.state.borrow_mut(), &c.app, &c.nas, true);
        assert!(!c.app.get_archive_running(), "it waits for the sheet");
        // A run on the archive begun all the same (the guard's own case).
        {
            let mut st = c.state.borrow_mut();
            let entries = core::read_queue(&c.queue()).unwrap().queue[0]
                .frames
                .iter()
                .cloned()
                .map(Item::queued)
                .collect();
            start(
                &mut st,
                &c.app,
                Kind::Queue,
                c.nas.clone(),
                "nas".into(),
                entries,
                String::new(),
            );
        }
        let token = c.state.borrow().archive.running.as_ref().unwrap().token;
        c.app.invoke_archive_answered(true);
        assert!(
            c.app.get_status().starts_with("not copied: another job"),
            "{}",
            c.app.get_status()
        );
        assert_eq!(
            c.state.borrow().archive.running.as_ref().unwrap().token,
            token
        );
        c.land();
        assert!(crate::cull::rejects_dir(&c.there).join("a.tif").is_file());
        assert!(!c.nas.join("local").exists(), "nothing backed up");
        c.done();
    }

    /// The open folder on the archive itself: refused, its rejects are
    /// the archive's own.
    #[test]
    fn a_folder_on_the_archive_is_refused() {
        let c = culled("on-archive");
        let on = c.nas.join("clients").join("shoot");
        crate::cull::move_rejects(&[on.join("a.tif")], &[0]).unwrap();
        c.state.borrow_mut().files = vec![on.join("b.tif")];
        c.app.invoke_archive_rejects_asked(0);
        assert_eq!(c.land(), 0);
        assert!(
            c.app.get_status().contains("is nas's own"),
            "{}",
            c.app.get_status()
        );
        c.done();
    }

    /// A folder of the tree shown alone is one folder, as the open
    /// folder is, even with nothing of its own in the list; a view over
    /// many folders says to pick one.
    #[test]
    fn a_folder_of_the_tree_alone_is_one_folder_and_a_view_of_many_is_not() {
        let c = culled("branch");
        let shoot = c.rejects.parent().unwrap().to_path_buf();
        {
            let mut st = c.state.borrow_mut();
            st.views.view = View::Branch {
                root: c.dir.join("local"),
                folder: shoot,
                deep: false,
            };
            st.files.clear();
        }
        c.sheet();
        assert!(
            crate::panel::told(&c.app.get_archive_rejects_facts())
                .starts_with("2 Rejects here, 2 Copies in archive, ")
        );
        c.app.invoke_archive_rejects_answered(0);
        c.state.borrow_mut().views.view = View::Roots(None);
        c.app.invoke_archive_rejects_asked(0);
        assert_eq!(c.land(), 0);
        assert_eq!(
            c.app.get_status(),
            "Remove rejects works on one folder: pick one in the tree with With subfolders off"
        );
        c.done();
    }

    /// A malformed entry is dropped and said when the queue is read.
    #[test]
    fn a_malformed_queue_entry_is_dropped_and_said() {
        let c = culled("malformed");
        std::fs::write(
            c.queue(),
            format!(
                "{{\"version\": 1, \"queue\": [{{\"archive\": \"{}\", \"frames\": [{{\"name\": \
                 \"broken.tif\"}}]}}]}}",
                c.nas.display()
            ),
        )
        .unwrap();
        heard_from(&mut c.state.borrow_mut(), &c.app, &c.nas, true);
        let status = c.app.get_status();
        assert!(
            status.starts_with("dropped from the archive queue as malformed"),
            "{status}"
        );
        assert_eq!(c.land(), 0, "nothing left to run");
        assert!(!c.queue().exists());
        c.done();
    }

    /// A run that goes quiet is set aside: the card down, said, no other
    /// job on that archive until it lands, and its end said late.
    #[test]
    fn a_run_set_aside_holds_the_archive_until_it_lands_late() {
        let c = culled("aside");
        c.sheet();
        ASIDE_NEXT.with(|a| a.set(true));
        c.app.invoke_archive_rejects_answered(1);
        let first: Vec<_> = SENT.with(|s| s.borrow_mut().drain(..).collect());
        for job in first {
            job(&c.state, &c.app, &c.worker);
        }
        assert!(!c.app.get_archive_running());
        assert!(
            c.app.get_status().contains("timed out after 30 s"),
            "{}",
            c.app.get_status()
        );
        // The look reads the copies' heads on the archive, and the run
        // moves them: both have a copy's wait.
        let waits = WAITS.with(|w| w.borrow().clone());
        assert_eq!(
            waits,
            [
                ("archive rejects look".into(), COPY_WAIT),
                ("archive rejects".into(), COPY_WAIT)
            ],
        );
        let held: Vec<_> = SENT.with(|s| s.borrow_mut().drain(..).collect());
        c.app.invoke_archive_rejects_asked(0);
        assert!(
            c.app.get_status().contains("still waiting on nas"),
            "{}",
            c.app.get_status()
        );
        assert_eq!(c.land(), 0);
        // It lands late: told to stop when set aside, it began nothing.
        SENT.with(|s| s.borrow_mut().extend(held));
        c.land();
        let status = c.app.get_status();
        assert!(
            status.starts_with("the timed-out job finished: nothing was moved on nas"),
            "{status}"
        );
        assert!(
            status.contains("canceled, 2 frames not reached"),
            "{status}"
        );
        assert!(
            status.contains("the 2 frames not reached are queued until"),
            "{status}"
        );
        assert!(c.there.join("a.tif").is_file());
        let read = core::read_queue(&c.queue()).unwrap();
        assert_eq!(read.queue[0].frames.len(), 2);
        // The archive's next answer runs them.
        heard_from(&mut c.state.borrow_mut(), &c.app, &c.nas, true);
        assert_eq!(c.land(), 1);
        assert!(crate::cull::rejects_dir(&c.there).join("a.tif").is_file());
        assert!(!c.queue().exists());
        // And the archive is free again.
        c.sheet();
        c.app.invoke_archive_rejects_answered(0);
        c.done();
    }

    /// A queue run set aside, lost, or canceled is tried again at the
    /// archive's next answer; a sheet's own Cancel queues nothing.
    #[test]
    fn a_queue_run_stopped_short_is_tried_again() {
        let c = culled("again");
        queued(&c);
        // Set aside: it lands late having moved nothing; the queue stays.
        ASIDE_NEXT.with(|a| a.set(true));
        heard_from(&mut c.state.borrow_mut(), &c.app, &c.nas, true);
        c.land();
        assert!(c.there.join("a.tif").is_file());
        assert_eq!(
            core::read_queue(&c.queue()).unwrap().queue[0].frames.len(),
            2
        );
        assert!(!c.state.borrow().archive.rejects.tried.contains(&c.nas));
        // Lost: the same.
        heard_from(&mut c.state.borrow_mut(), &c.app, &c.nas, true);
        let token = c.state.borrow().archive.run_token;
        SENT.with(|s| s.borrow_mut().clear());
        land_run(&c.state, &c.app, &c.worker, token, Heard::Lost);
        assert!(!c.state.borrow().archive.rejects.tried.contains(&c.nas));
        // Canceled by the user: it holds. The passes that follow, or the
        // next poll, do not run it again.
        heard_from(&mut c.state.borrow_mut(), &c.app, &c.nas, true);
        super::super::cancel(&c.state.borrow(), &c.app);
        c.land();
        assert!(c.there.join("a.tif").is_file());
        assert!(c.state.borrow().archive.rejects.tried.contains(&c.nas));
        heard_from(&mut c.state.borrow_mut(), &c.app, &c.nas, true);
        assert_eq!(c.land(), 0);
        assert_eq!(
            core::read_queue(&c.queue()).unwrap().queue[0].frames.len(),
            2
        );
        // The archive away and back again: now it runs.
        heard_from(&mut c.state.borrow_mut(), &c.app, &c.nas, false);
        heard_from(&mut c.state.borrow_mut(), &c.app, &c.nas, true);
        assert_eq!(c.land(), 1);
        assert!(!c.queue().exists());
        c.done();
    }

    /// The user's Cancel, then the share hangs on the frame under way:
    /// set aside, it lands late, and the frames the user canceled are
    /// not queued.
    #[test]
    fn a_hand_cancel_then_set_aside_queues_nothing() {
        let c = culled("hand-then-aside");
        c.sheet();
        ASIDE_NEXT.with(|a| a.set(true));
        c.app.invoke_archive_rejects_answered(1);
        super::super::cancel(&c.state.borrow(), &c.app);
        c.land();
        let status = c.app.get_status();
        assert!(status.starts_with("the timed-out job finished"), "{status}");
        assert!(!status.contains("queued"), "{status}");
        assert!(!c.queue().exists());
        assert!(c.there.join("a.tif").is_file());
        c.done();
    }

    /// A sheet's move the user canceled is not queued.
    #[test]
    fn a_sheet_move_canceled_by_hand_is_not_queued() {
        let c = culled("hand-cancel");
        c.sheet();
        c.app.invoke_archive_rejects_answered(1);
        super::super::cancel(&c.state.borrow(), &c.app);
        c.land();
        assert!(!c.queue().exists());
        c.done();
    }

    /// The sheet's buttons themselves, clicked: the red delete
    /// permanently, and the move. The sheet is asked for as the Rejects
    /// menu's item asks (its picks are tested with the menu).
    #[test]
    fn the_buttons_clicked_answer_as_they_say() {
        let c = culled("clicks");
        c.state
            .borrow_mut()
            .sheets
            .trash_refused
            .insert(c.there.clone());
        // The menu's one archive's item.
        c.app.invoke_archive_rejects_asked(0);
        assert_eq!(c.land(), 1);
        assert!(c.app.get_archive_rejects_open());
        crate::testing::click_id(&c.app, "ArchiveRejectsSheet::permanent-button");
        assert!(!c.app.get_archive_rejects_open());
        assert_eq!(c.land(), 1);
        assert!(!c.there.join("a.tif").exists() && !c.there.join("b.tif").exists());
        assert!(
            c.app
                .get_status()
                .starts_with("on nas, deleted permanently"),
            "{}",
            c.app.get_status()
        );
        c.done();
    }

    #[test]
    fn the_move_button_clicked_moves() {
        let c = culled("click-move");
        c.app.set_panel_tab("Cull".into());
        c.sheet();
        crate::testing::click_id(&c.app, "ArchiveRejectsSheet::move-button");
        assert_eq!(c.land(), 1);
        assert!(crate::cull::rejects_dir(&c.there).join("a.tif").is_file());
        c.done();
    }

    /// The indexer's words drive the queue: a pass skipped over the
    /// archive makes it due again, a pass landed over it runs it.
    #[test]
    fn the_indexers_words_drive_the_queue() {
        let c = culled("told");
        queued(&c);
        crate::STATE.with(|s| *s.borrow_mut() = Some(c.state.clone()));
        c.state
            .borrow_mut()
            .archive
            .rejects
            .tried
            .insert(c.nas.clone());
        crate::library::told(
            &c.app,
            crate::library::Told::Skipped {
                path: c.nas.clone(),
                root: c.nas.clone(),
                launch: false,
                generation: None,
                first: true,
                slow: false,
            },
        );
        assert!(!c.state.borrow().archive.rejects.tried.contains(&c.nas));
        assert_eq!(c.land(), 0);
        crate::library::told(
            &c.app,
            crate::library::Told::Background {
                path: c.nas.join("clients"),
                launch: false,
                report: greycard_library::Report::default(),
                seconds: 0.0,
                error: None,
            },
        );
        assert!(c.app.get_archive_running(), "{}", c.app.get_status());
        assert_eq!(c.land(), 1);
        assert!(crate::cull::rejects_dir(&c.there).join("a.tif").is_file());
        crate::STATE.with(|s| *s.borrow_mut() = None);
        c.done();
    }

    /// A confirm refused because another job holds the card closes the
    /// sheet, rather than leave it up with the keys gone to the window.
    #[test]
    fn a_refused_answer_closes_the_sheet() {
        let c = culled("refused");
        c.sheet();
        {
            let mut st = c.state.borrow_mut();
            let items = vec![Item::queued(
                st.archive.rejects.look.as_ref().unwrap().items()[0]
                    .entry
                    .clone(),
            )];
            let nas = c.nas.clone();
            start(
                &mut st,
                &c.app,
                Kind::Queue,
                nas,
                "nas".into(),
                items,
                String::new(),
            );
        }
        c.app.set_archive_rejects_open(true);
        c.app.invoke_archive_rejects_answered(1);
        assert!(!c.app.get_archive_rejects_open());
        assert!(c.app.get_status().starts_with("nothing done: another job"));
        c.land();
        c.done();
    }

    /// Cancel through the card stops the run between frames; a run whose
    /// thread ends without a report lets go of the window.
    #[test]
    fn cancel_and_a_lost_run() {
        let c = culled("cancel");
        c.sheet();
        c.app.invoke_archive_rejects_answered(1);
        super::super::cancel(&c.state.borrow(), &c.app);
        assert!(
            c.app
                .get_archive_line()
                .contains("stopping after this frame")
        );
        c.land();
        assert!(
            c.app
                .get_status()
                .contains("canceled, 2 frames not reached"),
            "{}",
            c.app.get_status()
        );
        assert!(c.there.join("a.tif").is_file());

        c.sheet();
        c.app.invoke_archive_rejects_answered(1);
        let token = c.state.borrow().archive.run_token;
        SENT.with(|s| s.borrow_mut().clear());
        land_run(&c.state, &c.app, &c.worker, token, Heard::Lost);
        assert!(!c.app.get_archive_running());
        assert!(c.state.borrow().archive.running.is_none());
        assert!(c.app.get_status().contains("stopped without a report"));
        c.done();
    }

    /// Enter is the move and never a delete; Tab moves nothing, so the
    /// red buttons are a click's alone; Escape is the no.
    #[test]
    fn enter_is_only_ever_the_move_and_tab_reaches_no_delete() {
        let app = window(1);
        let answers = Rc::new(RefCell::new(Vec::new()));
        let seen = answers.clone();
        app.on_archive_rejects_answered(move |a| seen.borrow_mut().push(a));
        app.set_archive_rejects_move("Move to rejects on nas".into());
        app.set_archive_rejects_trash("Delete from nas (to the trash)".into());
        app.set_archive_rejects_permanent("Delete from nas permanently".into());
        app.set_archive_rejects_open(true);
        for _ in 0..4 {
            press(&app, Key::Tab);
            press(&app, Key::Backtab);
            press(&app, Key::Tab);
        }
        press(&app, " ");
        assert!(answers.borrow().is_empty(), "{:?}", answers.borrow());
        press(&app, Key::Return);
        assert_eq!(*answers.borrow(), [1]);
        // Nothing to move: Enter is nothing at all, on a sheet of its
        // own (a fresh window, so the keys are the sheet's and not the
        // window's, which the first answer gave them back to).
        let app = window(1);
        let answers = Rc::new(RefCell::new(Vec::new()));
        let seen = answers.clone();
        app.on_archive_rejects_answered(move |a| seen.borrow_mut().push(a));
        app.set_archive_rejects_trash("Delete from nas".into());
        app.set_archive_rejects_open(true);
        press(&app, Key::Tab);
        press(&app, Key::Return);
        press(&app, " ");
        assert!(answers.borrow().is_empty(), "{:?}", answers.borrow());
        press(&app, Key::Escape);
        assert_eq!(*answers.borrow(), [0]);
    }
}
