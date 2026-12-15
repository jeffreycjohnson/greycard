//! The roots' looks: whether each root answers, one look a root at
//! most.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

#[cfg(test)]
use super::tests;
use super::{Checks, Ladder, ROOT_WAIT, online};

/// The editor's looks at the roots.
static CHECKS: LazyLock<Checks> = LazyLock::new(|| Checks::new(online));

/// Which roots are offline, by [`Checks::offline`].
pub(super) fn offline_of(roots: &[PathBuf], wait: Duration) -> HashSet<PathBuf> {
    #[cfg(test)]
    let (roots, mut hung): (Vec<PathBuf>, HashSet<PathBuf>) = {
        let (hung, rest): (Vec<PathBuf>, Vec<PathBuf>) =
            roots.iter().cloned().partition(|r| tests::not_answering(r));
        (rest, hung.into_iter().collect())
    };
    #[cfg(not(test))]
    let (roots, mut hung) = (roots.to_vec(), HashSet::new());
    // Every root looked at together, each on a thread of its own, the
    // wait shared.
    hung.extend(CHECKS.offline(roots.as_slice(), wait));
    hung
}

/// The library's roots, all of them, for the looks: each on a ladder of
/// its own ([`Checks::set_roots`]).
pub(super) fn set_roots(roots: &[PathBuf]) {
    CHECKS.set_roots(roots);
}

/// Whether `path` is there, by the editor's looks ([`Checks::answers`]):
/// `None` when it has not answered within `wait`, or its last look is
/// still out. In a test a path the test names does not answer, without
/// a look.
pub(crate) fn answer_of(path: &Path, wait: Duration) -> Option<bool> {
    // In a test, in place: the clock's wait under a loaded machine is
    // no test's business, and a path that does not answer is said so.
    #[cfg(test)]
    return {
        let _ = wait;
        tests::LOOKED.with(|l| l.borrow_mut().push(path.to_path_buf()));
        (!tests::not_answering(path)).then(|| online(path))
    };
    #[cfg_attr(test, allow(unreachable_code))]
    CHECKS
        .answers(&[path.to_path_buf()], wait)
        .remove(path)
        .flatten()
}

/// Each of `paths` looked at as [`answer_of`] looks: whether it is
/// there, or `None` when it has not answered within `wait` (or its last
/// look is still out). At most [`LOOKS_AT_ONCE`] at a time, each batch
/// with the wait shared; once one in a batch has not answered, the rest
/// are not looked at and are taken for no answer, so the whole holds its
/// caller for one wait at most and never asks for more threads than that.
pub(crate) fn answers_of(paths: &[PathBuf], wait: Duration) -> HashMap<PathBuf, Option<bool>> {
    let mut answers = HashMap::new();
    let mut quiet = false;
    for batch in paths.chunks(LOOKS_AT_ONCE) {
        if quiet {
            answers.extend(batch.iter().map(|p| (p.clone(), None)));
            continue;
        }
        #[cfg(test)]
        let got: HashMap<PathBuf, Option<bool>> = batch
            .iter()
            .map(|p| (p.clone(), answer_of(p, wait)))
            .collect();
        #[cfg(not(test))]
        let got = CHECKS.answers(batch, wait);
        quiet = got.values().any(Option::is_none);
        answers.extend(got);
    }
    answers
}

/// How many paths [`answers_of`] looks at together.
const LOOKS_AT_ONCE: usize = 16;

/// The looks a list's read makes at the folders under the roots and at
/// the frame on screen (issue 615): apart from the roots' own, so a
/// root's turn never waits on its folders, and one look a path at most,
/// so a folder on a share that does not answer holds one thread however
/// many reads ask of it ([`Checks`]).
static PATHS: LazyLock<Checks> = LazyLock::new(|| Checks::new(there));

/// Whether `path` can be read: a folder listed, a file found.
pub(super) fn there(path: &Path) -> bool {
    match std::fs::metadata(path) {
        Ok(m) if m.is_dir() => std::fs::read_dir(path).is_ok(),
        Ok(_) => true,
        Err(_) => false,
    }
}

/// How long one look of a list's read at a set of folders may take in
/// all (`look_at` in [`super::Look::run`], made twice: for the local
/// rows' folders, then for the archives'): past it, the folders not
/// looked at yet are taken for no answer, and their frames kept from the
/// index for this read. On a share that answers each folder in two
/// seconds, a thousand folders would hold the list for minutes.
pub(super) const FOLDERS_WAIT: Duration = Duration::from_secs(6);

/// Each of `paths` (folders under the roots, the frame on screen) looked
/// at for a list's read: whether it can be read ([`there`]), or `None`
/// when it has not answered within `wait`, or its last look is still
/// out, by [`answers_in`] with [`FOLDERS_WAIT`]. In a test a path the
/// test names does not answer, without a look, and the rest are looked
/// at in place, unless the test hands over looks of its own
/// (`tests::PATH_CHECKS`).
pub(super) fn paths_answer(paths: &[PathBuf], wait: Duration) -> HashMap<PathBuf, Option<bool>> {
    #[cfg(test)]
    return match tests::PATH_CHECKS.with(|c| *c.borrow()) {
        Some((checks, wait, budget)) => answers_in(checks, paths, wait, budget),
        None => {
            let _ = wait;
            paths
                .iter()
                .map(|p| (p.clone(), (!tests::not_answering(p)).then(|| there(p))))
                .collect()
        }
    };
    #[cfg_attr(test, allow(unreachable_code))]
    answers_in(&PATHS, paths, wait, FOLDERS_WAIT)
}

/// The looks of a list's read that have answered forgotten, and the
/// mounts of paths not in `keep` with no look out: what is kept for its
/// folders stays the size of the view's.
pub(super) fn forget_paths_but(keep: &HashSet<PathBuf>) {
    #[cfg(test)]
    if let Some((checks, _, _)) = tests::PATH_CHECKS.with(|c| *c.borrow()) {
        checks.forget_answered(keep);
        return;
    }
    PATHS.forget_answered(keep);
}

/// `paths` looked at by `checks` in their order, [`LOOKS_AT_ONCE`]
/// together with the wait shared. Once a path has not answered, the
/// paths after it on the same mount (its ladder) are not looked at and
/// are taken for no answer; those on other mounts still are, so a share
/// that hangs never holds back a local disk's folders. Once `budget` has
/// gone by, nothing more is looked at. So the whole holds its caller for
/// `budget` and one `wait` at most, and asks for no more than a batch of
/// threads a mount beyond the looks already out.
pub(super) fn answers_in(
    checks: &Checks,
    paths: &[PathBuf],
    wait: Duration,
    budget: Duration,
) -> HashMap<PathBuf, Option<bool>> {
    let until = std::time::Instant::now() + budget;
    checks.resolve_ladders(paths);
    let ladders: Vec<Ladder> = {
        let of = checks.ladder_of.lock().unwrap_or_else(|e| e.into_inner());
        paths
            .iter()
            .map(|p| {
                of.get(p)
                    .cloned()
                    .unwrap_or_else(|| Ladder::Mount(p.clone()))
            })
            .collect()
    };
    let mut answers = HashMap::with_capacity(paths.len());
    let mut quiet: HashSet<&Ladder> = HashSet::new();
    let mut next = 0;
    while next < paths.len() {
        if std::time::Instant::now() >= until {
            answers.extend(paths[next..].iter().map(|p| (p.clone(), None)));
            break;
        }
        let mut batch: Vec<PathBuf> = Vec::new();
        let mut of: Vec<&Ladder> = Vec::new();
        while next < paths.len() && batch.len() < LOOKS_AT_ONCE {
            if quiet.contains(&ladders[next]) {
                answers.insert(paths[next].clone(), None);
            } else {
                batch.push(paths[next].clone());
                of.push(&ladders[next]);
            }
            next += 1;
        }
        if batch.is_empty() {
            continue;
        }
        let got = checks.answers(&batch, wait);
        for (p, ladder) in batch.iter().zip(of) {
            if got.get(p).copied().flatten().is_none() {
                quiet.insert(ladder);
            }
        }
        answers.extend(got);
    }
    answers
}

impl Checks {
    /// The looks that have answered forgotten (one that found its path
    /// there, granted by its ladder, starting the ladder over first, as
    /// the next look at it would), and the ladders resolved for paths
    /// neither in `keep` nor with a look out.
    pub(super) fn forget_answered(&self, keep: &HashSet<PathBuf>) {
        let out_now: HashSet<PathBuf> = {
            let mut out = self.out.lock().unwrap_or_else(|e| e.into_inner());
            let mut ladders = self.ladders.lock().unwrap_or_else(|e| e.into_inner());
            let ladder_of = self.ladder_of.lock().unwrap_or_else(|e| e.into_inner());
            out.retain(|path, look| {
                let answered = *look.answer.0.lock().unwrap_or_else(|e| e.into_inner());
                match answered {
                    None => true,
                    Some(there) => {
                        if there
                            && look.granted
                            && let Some(ladder) = ladder_of.get(path)
                        {
                            ladders.remove(ladder);
                        }
                        false
                    }
                }
            });
            out.keys().cloned().collect()
        };
        self.ladder_of
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|p, _| keep.contains(p) || out_now.contains(p));
        self.said
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|p| out_now.contains(p));
    }

    /// How many paths a look is kept for, and how many have a ladder
    /// resolved.
    #[cfg(test)]
    pub(super) fn kept(&self) -> (usize, usize) {
        (
            self.out.lock().unwrap_or_else(|e| e.into_inner()).len(),
            self.ladder_of
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .len(),
        )
    }
}

/// Whether `root` answers the roots' look: up to 3 s, then a second
/// try on the same look up to [`PASS_PATIENCE`] from when it was asked,
/// and at once no while a look older than that is still out. The
/// indexer asks it before each pass over a root, on its own thread. A
/// root slow to answer on a loaded machine is not a share gone away,
/// and a pass skipped is put by and its root looked at again after a
/// while (`library::Retries` for a local root); a share that is gone
/// costs the second wait once, since its look is out after.
pub(crate) fn answers(root: &Path) -> bool {
    answer_of(root, ROOT_WAIT)
        .or_else(|| answer_of(root, PASS_PATIENCE))
        .unwrap_or(false)
}

/// How long the indexer's look at a root waits in all before its pass
/// is skipped.
pub(crate) const PASS_PATIENCE: Duration = Duration::from_secs(6);
