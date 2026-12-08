use std::rc::Rc;

use crate::tr;
use greycard_edit::Edit;
use greycard_edit::retouch::{FillChoice, Method as RetouchMethod, Patch, Stroke};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::ai::{FillHaves, FillNotHere};
use crate::panel::assets::offer_model;
use crate::panel::edit::develop_soon;
use crate::panel::viewport::{ViewMap, source_known, source_to_view, view_to_source};
use crate::worker::Worker;
use crate::{App, Shared, State, outline};

/// What the status line says while a repair tool is in hand.
pub(crate) fn retouch_hint() -> String {
    tr!("click or drag to repair; scroll for size; drag pins to move; Esc to finish")
}

/// What the window says of a card short of the remove: `need` and the
/// card's memory, `have` (its whole, where it can never run, or what is
/// free now, where a fill failed for it), bytes, to a tenth of a GiB.
pub(crate) fn card_short(need: u64, have: u64) -> String {
    let gib = |b: u64| format!("{:.1}", b as f64 / (1u64 << 30) as f64);
    // A card short of the generative remove: its need and the card's
    // memory, whole or free now, in GiB to a tenth.
    tr!(
        "Needs {need} GiB VRAM, {have} available. Use Patch.",
        need = gib(need),
        have = gib(have)
    )
}

/// What the window says of a removal refused for memory greycard itself
/// holds, not another program's nor the card's size (issue 310): `need`
/// and the card's free memory, `have`, bytes, to a tenth of a GiB.
pub(crate) fn card_short_ours(need: u64, have: u64) -> String {
    let gib = |b: u64| format!("{:.1}", b as f64 / (1u64 << 30) as f64);
    // A card short of the generative remove by what greycard's own
    // memory holds, even with other programs closed: its need and the
    // card's free memory, in GiB to a tenth; Patch still works.
    tr!(
        "Needs {need} GiB VRAM, {have} free; greycard holds the rest. Use Patch.",
        need = gib(need),
        have = gib(have)
    )
}

/// What the window says of a removal too large for this card at any
/// size it may run at, judged from its window before the walk (issue
/// 310): no free figure, since freeing memory would not help; the
/// figures are the log's.
pub(crate) fn card_too_large() -> String {
    // A removal too large for the card whatever is closed or freed;
    // Patch still works.
    tr!("The fill is too large for this card. Use Patch.")
}

/// Why a Fill choice can never run here, as the panel greys it.
fn not_here(why: FillNotHere) -> String {
    match why {
        FillNotHere::Card { need, have } => card_short(need, have),
        FillNotHere::NoGpu => why.words(),
    }
}

/// A patch's shape in the picture's units: the rings of its edge and
/// of its feather's start, for the points, radius and feather they
/// were contoured for.
pub(crate) struct PatchShape {
    key: (Vec<Stroke>, f32),
    edge: Vec<Vec<(f32, f32)>>,
    feather: Vec<Vec<(f32, f32)>>,
}

/// A patch's edge on the view and where its feather begins, as a
/// Path's commands: the rings contoured in the picture's units (kept
/// in `shape` until the patch changes), each point mapped as the
/// handles are, so it turns, zooms and pans with the picture. A patch
/// of several strokes is outlined as their union.
pub(crate) fn patch_outlines(
    shape: &mut Option<PatchShape>,
    patch: &Patch,
    map: &ViewMap,
) -> (String, String) {
    patch_outlines_at(shape, patch, map, [0.0, 0.0])
}

/// [`patch_outlines`] with every point moved by `by`, in the picture's
/// units, before it is mapped: the same rings, so the cache is shared.
pub(crate) fn patch_outlines_at(
    shape: &mut Option<PatchShape>,
    patch: &Patch,
    map: &ViewMap,
    by: [f32; 2],
) -> (String, String) {
    let key = (patch.stroke_list(), patch.feather);
    if shape.as_ref().is_none_or(|s| s.key != key) {
        let strokes: Vec<(Vec<(f32, f32)>, f32)> = key
            .0
            .iter()
            .map(|s| (s.points.iter().map(|p| (p[0], p[1])).collect(), s.radius))
            .collect();
        // Each stroke's radius times `k`, contoured in cells a quarter
        // of the least of them, so a spot is a polygon of two dozen
        // sides or so.
        let rings = |k: f32| {
            let list: Vec<(&[(f32, f32)], f32)> =
                strokes.iter().map(|(p, r)| (p.as_slice(), r * k)).collect();
            let least = list.iter().map(|s| s.1).fold(f32::MAX, f32::min);
            outline::contours_of(&list, least / 4.0)
        };
        // The feather's start as the engine draws it: the radius
        // less the feather, and never quite nothing.
        let feather = if patch.feather > 0.01 {
            rings((1.0 - patch.feather.clamp(0.0, 1.0)).max(0.02))
        } else {
            Vec::new()
        };
        *shape = Some(PatchShape {
            key,
            edge: rings(1.0),
            feather,
        });
    }
    let shape = shape.as_ref().expect("just made");
    let mapped = |rings: &[Vec<(f32, f32)>]| {
        let on_view: Vec<Vec<(f32, f32)>> = rings
            .iter()
            .map(|ring| {
                ring.iter()
                    .map(|&(u, v)| map.to_view(u + by[0], v + by[1]))
                    .collect()
            })
            .collect();
        outline::commands(&on_view)
    };
    (mapped(&shape.edge), mapped(&shape.feather))
}

/// The chosen patch's handles on the view, with a tool in hand: its
/// center, and its source. None until the frame's size is known
/// ([`source_known`]).
pub(crate) fn patch_handles(st: &State, app: &App, edit: &Edit) -> Vec<crate::Pt> {
    let selected = usize::try_from(app.get_patch())
        .ok()
        .and_then(|i| edit.retouch.patches.get(i));
    match (st.develop.retouching, selected) {
        (Some(_), Some(p)) if source_known(st) => {
            let map = ViewMap::of(st, app);
            let c = p.center();
            let mut v = vec![map.to_view(c[0], c[1])];
            if let Some(s) = p.source {
                v.push(map.to_view(c[0] + s[0], c[1] + s[1]));
            }
            v.into_iter().map(|(x, y)| crate::Pt { x, y }).collect()
        }
        _ => Vec::new(),
    }
}

/// The chosen heal or clone's outline moved to its source, as a
/// Path's commands, while the Retouch tab shows: what the source
/// covers, beside the destination's own edge. Empty for a patch with
/// no source (a Fill).
pub(crate) fn source_outline(st: &mut State, app: &App, edit: &Edit) -> String {
    if app.get_panel_tab() != "Retouch" || !source_known(st) {
        return String::new();
    }
    let map = ViewMap::of(st, app);
    let patch = usize::try_from(app.get_patch())
        .ok()
        .and_then(|i| edit.retouch.patches.get(i));
    match patch.and_then(|p| p.source.map(|s| (p, s))) {
        Some((p, s)) => patch_outlines_at(&mut st.develop.patch_shape, p, &map, s).0,
        None => String::new(),
    }
}

/// The patches' outlines on the view while the Retouch tab shows: the
/// chosen one's, and beside it the one's whose row is under the
/// pointer, drawn the same way.
pub(crate) fn shown_outlines(st: &mut State, app: &App, edit: &Edit) -> (String, String) {
    if app.get_panel_tab() != "Retouch" || !source_known(st) {
        return (String::new(), String::new());
    }
    let map = ViewMap::of(st, app);
    let patch = |i: i32| {
        usize::try_from(i)
            .ok()
            .and_then(|i| edit.retouch.patches.get(i))
    };
    let (mut edge, mut feather) = match patch(app.get_patch()) {
        Some(p) => patch_outlines(&mut st.develop.patch_shape, p, &map),
        None => (String::new(), String::new()),
    };
    if let Some(p) = patch(app.get_patch_lit()).filter(|_| app.get_patch_lit() != app.get_patch()) {
        let (e, f) = patch_outlines(&mut st.develop.lit_shape, p, &map);
        edge.push_str(&e);
        feather.push_str(&f);
    }
    // What the Fill painted and has not made, drawn as a repair being
    // drawn is.
    let (e, f) = crate::panel::painted::outlines(st, app);
    edge.push_str(&e);
    feather.push_str(&f);
    (edge, feather)
}

/// The edges of the Fill patches whose fills the worker is still to
/// make, on any tab, as a Path's commands: drawn dimmed where the
/// picture still shows what they cover. Empty in the crop.
pub(crate) fn pending_outlines(st: &mut State, app: &App, edit: &Edit) -> String {
    if st.develop.fills_pending.is_empty() || app.get_crop_mode() || !source_known(st) {
        st.develop.pending_shapes.clear();
        return String::new();
    }
    let map = ViewMap::of(st, app);
    let pending = st.develop.fills_pending.clone();
    st.develop
        .pending_shapes
        .retain(|id, _| pending.contains(id));
    let mut edge = String::new();
    for p in edit
        .retouch
        .patches
        .iter()
        .filter(|p| pending.contains(&p.id))
    {
        let shape = st.develop.pending_shapes.entry(p.id).or_default();
        edge.push_str(&patch_outlines(shape, p, &map).0);
    }
    edge
}

/// The patches' names on the panel, the chosen one's values on its
/// sliders, and whether its row has "Another": a Fill the generative
/// remove made, by what the last develop said ([`took_engines`]).
pub(crate) fn show_patches(st: &State, edit: &Edit, app: &App) {
    let names: Vec<slint::SharedString> = edit
        .retouch
        .patches
        .iter()
        .map(|p| p.name().into())
        .collect();
    app.set_patch_names(ModelRc::new(VecModel::from(names)));
    let chosen = usize::try_from(app.get_patch())
        .ok()
        .filter(|&i| i < edit.retouch.patches.len());
    app.set_patch(chosen.map_or(-1, |i| i as i32));
    let chosen = chosen.and_then(|i| edit.retouch.patches.get(i));
    // A chosen Fill's values are its sliders' only with no tool in
    // hand; with one, the sliders are the brush's.
    if let Some(p) = chosen.filter(|p| !brush_only(st, p)) {
        app.set_patch_size(p.radius);
        app.set_patch_feather(p.feather);
        app.set_patch_opacity(p.opacity);
    }
    crate::panel::painted::show(st, app);
    app.set_patch_varies(chosen.is_some_and(|p| made_by_remove(st, p)));
    show_missed(st, edit, app);
    show_fill(st, chosen, app);
}

/// Why a Fill of the open frame's edit did not run as it asks, as a
/// develop said it: its row's sign.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Missed {
    /// Its model failed on it: the sign asks again.
    Failed,
    /// Its model is not downloaded: the sign offers it.
    Model(&'static greycard_ai::Model),
    /// It cannot run on this machine (no ONNX Runtime, no WebGPU for
    /// the remove, or a card under its need): nothing to try.
    Here,
}

/// The Fills that did not run as asked, by patch id, and the frame a
/// develop said so of: patch ids are each edit's own, so another
/// frame's panel, put up before its develop lands, shows none of them.
#[derive(Debug, Default)]
pub(crate) struct FillsMissed {
    of: Option<crate::worker::DevelopOf>,
    by_id: std::collections::HashMap<u64, Missed>,
}

impl FillsMissed {
    /// Those of a develop of `of`.
    pub(crate) fn of(
        of: Option<crate::worker::DevelopOf>,
        by_id: std::collections::HashMap<u64, Missed>,
    ) -> Self {
        Self { of, by_id }
    }

    /// Why the patch `id` of the frame current in `st` did not run.
    pub(crate) fn get(&self, st: &State, id: u64) -> Option<Missed> {
        if self.of != crate::panel::edit::develop_of(st) {
            return None;
        }
        self.by_id.get(&id).copied()
    }
}

impl Missed {
    /// The row's `patch-missed` value.
    fn row(self) -> i32 {
        match self {
            Missed::Failed => 1,
            Missed::Model(_) => 2,
            Missed::Here => 3,
        }
    }
}

/// The Fills of `edit` that a develop's `fills` says did not run as
/// asked, by patch id: a model missing, the remove with no GPU, or a
/// failure, the ones no try again helps apart. A remove's model is
/// not offered where the remove can never run.
pub(crate) fn missed(
    st: &State,
    edit: &Edit,
    fills: &crate::worker::FillReport,
) -> std::collections::HashMap<u64, Missed> {
    // Asked only of a remove's model missing: it reads the store's
    // files, and every develop's landing comes here.
    let removes = std::cell::OnceCell::new();
    let removes = || {
        *removes.get_or_init(|| {
            FillHaves::of(st.develop.store.as_ref())
                .why_not(FillChoice::Best)
                .is_none()
        })
    };
    let id = |name: &str| {
        edit.retouch
            .patches
            .iter()
            .find(|p| p.name() == name)
            .map(|p| p.id)
    };
    let missing = fills.missing.iter().map(|(name, model)| {
        let remove = model.id == greycard_ai::REMOVE.id || model.id == greycard_ai::REMOVE_FAST.id;
        let why = if remove && !removes() {
            Missed::Here
        } else {
            Missed::Model(model)
        };
        (name.as_str(), why)
    });
    let no_gpu = fills
        .no_gpu
        .iter()
        .map(|name| (name.as_str(), Missed::Here));
    let failed = fills.failed.iter().map(|(name, _)| {
        let why = if fills.never.contains(name) {
            Missed::Here
        } else {
            Missed::Failed
        };
        (name.as_str(), why)
    });
    missing
        .chain(no_gpu)
        .chain(failed)
        .filter_map(|(name, why)| id(name).map(|id| (id, why)))
        .collect()
}

/// Each patch row's sign for a Fill that did not run as asked
/// ([`Missed`]), set only when it changes.
pub(crate) fn show_missed(st: &State, edit: &Edit, app: &App) {
    let rows: Vec<i32> = edit
        .retouch
        .patches
        .iter()
        .map(|p| st.develop.fills_missed.get(st, p.id).map_or(0, Missed::row))
        .collect();
    if !app.get_patch_missed().iter().eq(rows.iter().copied()) {
        app.set_patch_missed(ModelRc::new(VecModel::from(rows)));
    }
}

/// The sign at row `row` pressed: a Fill that failed is asked for
/// again, its failure let go in the worker and the frame developed,
/// and one waiting on its model has it offered, a decline let go.
/// True when the frame is to develop again.
pub(crate) fn missed_pressed(st: &mut State, app: &App, worker: &Worker, row: usize) -> bool {
    let Some(id) = st.develop.edit.retouch.patches.get(row).map(|p| p.id) else {
        return false;
    };
    match st.develop.fills_missed.get(st, id) {
        Some(Missed::Failed) => {
            tracing::info!("fill {id}: asked for again, from its row");
            st.develop.fills_missed.by_id.remove(&id);
            // Failed for no runtime where one can be fetched: its offer,
            // declined with the fill model's, is let go, so the
            // develop's landing makes it again (`deliver`).
            if let Err(why) = greycard_ai::runtime::status()
                && let Some(runtime) = why.fetchable()
            {
                st.sheets
                    .declined
                    .retain(|d| *d != runtime.id && *d != greycard_ai::FILL.id);
            }
            show_missed(st, &st.develop.edit, app);
            worker.try_fill_again(id);
            true
        }
        Some(Missed::Model(model)) => {
            st.sheets.declined.retain(|d| *d != model.id);
            if !st.sheets.fetching {
                offer_model(st, app, model, false);
            }
            false
        }
        Some(Missed::Here) | None => false,
    }
}

/// Whether the sliders, the wheel and the brush keys set the brush
/// rather than `chosen`: a chosen Fill with a repair tool in hand. A
/// Fill is resized with no tool in hand, its sliders let go before it
/// is made again; a notch or a key never starts a generation.
pub(crate) fn brush_only(st: &State, chosen: &Patch) -> bool {
    chosen.method == RetouchMethod::Fill && st.develop.retouching.is_some()
}

/// What a Fill drawn next asks to be made by: the last chosen, else
/// the machine's default.
pub(crate) fn sticky_fill(st: &State, haves: FillHaves) -> FillChoice {
    st.develop
        .fill_choice
        .unwrap_or_else(|| haves.default_choice(crate::ai::unified()))
}

/// What a Fill drawn now is made by, here.
pub(crate) fn drawn_fill(st: &State) -> FillChoice {
    let haves = FillHaves::of(st.develop.store.as_ref());
    haves.drawn(sticky_fill(st, haves))
}

/// The Fill choice on the panel, with the Fill in hand or a Fill
/// chosen: the chosen Fill's own, else what the next is made by, and
/// for each option ([`FillChoice::ALL`]) why it can never run here,
/// "" when it can or only waits for a download.
fn show_fill(st: &State, chosen: Option<&Patch>, app: &App) {
    let haves = FillHaves::of(st.develop.store.as_ref());
    let chosen = chosen.filter(|p| p.method == RetouchMethod::Fill);
    app.set_fill_shown(st.develop.retouching == Some(RetouchMethod::Fill) || chosen.is_some());
    let current = chosen.map_or_else(|| haves.drawn(sticky_fill(st, haves)), |p| p.fill_choice());
    app.set_fill_choice(current.name().into());
    let why: Vec<slint::SharedString> = FillChoice::ALL
        .iter()
        .map(|&c| haves.why_not(c).map_or_else(String::new, not_here).into())
        .collect();
    app.set_fill_why_not(ModelRc::new(VecModel::from(why)));
}

/// `choice` taken: what a Fill drawn next is made by, this session and
/// the next.
pub(crate) fn choose_fill(st: &mut State, choice: FillChoice) {
    st.develop.fill_choice = Some(choice);
    crate::panel::crop::keep_in_file(st, |s| s.fill_choice = choice.name().into());
}

/// The choice made, in the panel or the Settings sheet: sticky for the
/// next Fill, and the chosen Fill made by it, which is another fill;
/// true when that patch changed. A choice that can never run here is
/// not taken; one whose model is not downloaded offers it, as choosing
/// Fill offers the remove, and is taken once it is chosen again.
pub(crate) fn fill_chosen(st: &mut State, app: &App, name: &str) -> bool {
    let Some(choice) = FillChoice::from_name(name) else {
        return false;
    };
    let haves = FillHaves::of(st.develop.store.as_ref());
    if haves.why_not(choice).is_some() {
        return false;
    }
    if let Some(model) = haves.missing(choice) {
        if !st.sheets.fetching {
            offer_model(st, app, model, false);
        }
        return false;
    }
    choose_fill(st, choice);
    let Some(p) = usize::try_from(app.get_patch())
        .ok()
        .and_then(|i| st.develop.edit.retouch.patches.get_mut(i))
        .filter(|p| p.method == RetouchMethod::Fill && p.fill_choice() != choice)
    else {
        return false;
    };
    p.set_fill_choice(choice);
    true
}

/// The remove's UNet opened ahead, on a thread of its own, for a Fill
/// it will make: called the moment the Fill is taken in hand, or its
/// choice changed with it in hand, so the load overlaps the drawing.
/// Nothing for LaMa's Fill, with no Fill in hand, or where the remove
/// keeps one session at a time (`greycard_ai::remove::prepare`).
fn prepare_remove(st: &State) {
    use greycard_ai::remove::Steps;
    if st.develop.retouching != Some(RetouchMethod::Fill) {
        return;
    }
    let steps = match drawn_fill(st) {
        FillChoice::Fast => Steps::Lcm4,
        FillChoice::Best => Steps::Euler25,
        FillChoice::Patch => return,
    };
    let Some(store) = st.develop.store.as_ref() else {
        return;
    };
    #[cfg(test)]
    {
        let _ = store;
        tests::PREPARED.with(|p| p.borrow_mut().push(steps));
    }
    #[cfg(not(test))]
    greycard_ai::remove::prepare(store, steps);
}

/// Whether `patch` is a Fill the generative remove made.
fn made_by_remove(st: &State, patch: &Patch) -> bool {
    patch.method == RetouchMethod::Fill
        && patch.remove
        && st.develop.fill_engines.get(&patch.id) == Some(&crate::ai::Engine::Remove)
}

/// A develop's word on which engine made each Fill patch, kept for the
/// rows: true when that changed what any row shows.
pub(crate) fn took_engines(st: &mut State, engines: &[(u64, crate::ai::Engine)]) -> bool {
    let mut changed = false;
    for &(id, engine) in engines {
        changed |= st.develop.fill_engines.insert(id, engine) != Some(engine);
    }
    changed
}

/// Whether choosing Fill offers the generative remove's model: LaMa
/// is in the store and the remove's is not, the machine has WebGPU,
/// and it has not been offered or declined this session.
pub(crate) fn offers_remove(have_fill: bool, have_remove: bool, webgpu: bool, asked: bool) -> bool {
    have_fill && !have_remove && webgpu && !asked
}

/// The chosen Fill's next variation: its seed moved on, which the
/// generative remove makes another fill of, recorded as the patch's
/// other edits are. The fills of earlier seeds stay kept, so an undo
/// is free.
pub(crate) fn another(st: &mut State, app: &App) -> bool {
    let Some(i) = usize::try_from(app.get_patch()).ok() else {
        return false;
    };
    let Some(p) = st.develop.edit.retouch.patches.get(i) else {
        return false;
    };
    if p.method != RetouchMethod::Fill || !p.remove {
        return false;
    }
    let p = &mut st.develop.edit.retouch.patches[i];
    p.seed = p.seed.wrapping_add(1);
    true
}

pub(crate) fn install(app: &App, state: &Rc<Shared>, worker: &Rc<Worker>) {
    // The repair tools: heal or clone in hand, a patch chosen, its
    // sliders, its handles, its deletion.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_retouch_toggled(move |kind| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            crate::panel::straight::taken(&mut st);
            let method = RetouchMethod::from_name(kind.as_str());
            if method.is_none() || st.develop.retouching == method {
                st.develop.retouching = None;
                app.set_retouch_mode("".into());
                crate::panel::deliver::drop_hint(&app, &mut st);
                show_patches(&st, &st.develop.edit, &app);
                return;
            }
            // A fill needs its model; offer it first.
            let have =
                |m: &greycard_ai::Model| st.develop.store.as_ref().is_some_and(|s| s.have(m));
            let (have_fill, have_remove) = (have(&greycard_ai::FILL), have(&greycard_ai::REMOVE));
            if method == Some(RetouchMethod::Fill) && !have_fill {
                if !st.sheets.fetching {
                    offer_model(&mut st, &app, &greycard_ai::FILL, false);
                }
                return;
            }
            // With LaMa in hand, the generative remove is offered once
            // on a machine that can run it; the tool is in hand
            // meanwhile, and declining it keeps LaMa.
            let asked = st.sheets.remove_offered
                || st.sheets.fetching
                || st.sheets.fetch.is_some()
                || st.sheets.declined.contains(&greycard_ai::REMOVE.id);
            let offer = method == Some(RetouchMethod::Fill)
                && offers_remove(have_fill, have_remove, crate::ai::on_webgpu(), asked);
            // The tool taken up: whatever else was in hand goes down
            // first, by the one way (`mask::put_down`).
            let develop = crate::panel::mask::put_down(&mut st, &app);
            st.develop.retouching = method;
            app.set_retouch_mode(kind);
            crate::panel::deliver::show_hint(&app, &mut st, &retouch_hint());
            show_patches(&st, &st.develop.edit, &app);
            if offer {
                st.sheets.remove_offered = true;
                offer_model(&mut st, &app, &greycard_ai::REMOVE, false);
            } else {
                prepare_remove(&st);
            }
            drop(st);
            if develop {
                app.invoke_develop_changed();
            }
        });
    }
    // What the Fill painted: made by Enter or Generate, let go by Esc.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_fill_generate(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            crate::panel::painted::generate(&mut state.borrow_mut(), &app);
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_fill_discard(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            crate::panel::painted::discard(&mut state.borrow_mut(), &app);
        });
    }
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_fill_chosen(move |name| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            let before = drawn_fill(&st);
            let changed = fill_chosen(&mut st, &app, &name);
            show_patches(&st, &st.develop.edit, &app);
            if drawn_fill(&st) != before {
                prepare_remove(&st);
            }
            if changed {
                develop_soon(&mut st, state.clone(), worker.clone(), app.as_weak());
            }
        });
    }
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_patch_another(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            if another(&mut st, &app) {
                develop_soon(&mut st, state.clone(), worker.clone(), app.as_weak());
            }
        });
    }
    // The sign on a Fill that did not run, pressed: asked for again, or
    // its model offered.
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_patch_retry(move |row| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            let Ok(row) = usize::try_from(row) else {
                return;
            };
            if missed_pressed(&mut st, &app, &worker, row) {
                develop_soon(&mut st, state.clone(), worker.clone(), app.as_weak());
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_patch_changed(move |i| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            // Let go of mid-stroke (Esc): the patch the press began
            // goes, never developed.
            if i == -1
                && let Some(j) = st.develop.patch_stroke.take()
                && j < st.develop.edit.retouch.patches.len()
            {
                st.develop.edit.retouch.patches.remove(j);
            }
            app.set_patch(i);
            show_patches(&st, &st.develop.edit, &app);
            app.window().request_redraw();
        });
    }
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_delete_patch(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            let Ok(i) = usize::try_from(app.get_patch()) else {
                return;
            };
            if i < st.develop.edit.retouch.patches.len() {
                st.develop.edit.retouch.patches.remove(i);
                app.set_patch(i as i32 - 1);
                show_patches(&st, &st.develop.edit, &app);
                develop_soon(&mut st, state.clone(), worker.clone(), app.as_weak());
            }
        });
    }
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_patch_edited(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            let Ok(i) = usize::try_from(app.get_patch()) else {
                return;
            };
            let brush = st
                .develop
                .edit
                .retouch
                .patches
                .get(i)
                .is_some_and(|p| brush_only(&st, p));
            if brush {
                return;
            }
            if let Some(p) = st.develop.edit.retouch.patches.get_mut(i) {
                // A repair of several strokes keeps them in proportion.
                p.resize(app.get_patch_size().clamp(0.002, 0.3));
                p.feather = app.get_patch_feather().clamp(0.0, 1.0);
                p.opacity = app.get_patch_opacity().clamp(0.0, 1.0);
                // A Fill is made again once its slider is let go, not
                // at each step of it.
                if p.method == RetouchMethod::Fill && app.get_patch_sliding() {
                    st.develop.fill_resized = true;
                    return;
                }
                develop_soon(&mut st, state.clone(), worker.clone(), app.as_weak());
            }
        });
    }
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_patch_settled(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            if std::mem::take(&mut st.develop.fill_resized) {
                develop_soon(&mut st, state.clone(), worker.clone(), app.as_weak());
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_patch_grabbed(move |handle| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            let Some(patch) = usize::try_from(app.get_patch())
                .ok()
                .and_then(|i| st.develop.edit.retouch.patches.get(i))
                .cloned()
            else {
                return;
            };
            let c = patch.center();
            let (u, v) = match (handle, patch.source) {
                (0, _) => (c[0], c[1]),
                (_, Some(s)) => (c[0] + s[0], c[1] + s[1]),
                _ => return,
            };
            let at = source_to_view(&st, &app, u, v);
            st.develop.patch_drag = Some((patch, handle.max(0) as usize, at));
        });
    }
    {
        let (state, app_weak, worker) = (state.clone(), app.as_weak(), worker.clone());
        app.on_patch_dragged(move |_, dx, dy| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            crate::panel::edit::drawing(&worker);
            let mut st = state.borrow_mut();
            let Some((grabbed, handle, at)) = st.develop.patch_drag.clone() else {
                return;
            };
            let p = view_to_source(&st, &app, at.0 + dx, at.1 + dy);
            let c = grabbed.center();
            let moved = if handle == 0 {
                let first = grabbed.points.first().copied().unwrap_or(c);
                grabbed.moved_to([first[0] + p.0 - c[0], first[1] + p.1 - c[1]])
            } else {
                Patch {
                    source: Some([p.0 - c[0], p.1 - c[1]]),
                    ..grabbed
                }
            };
            if let Some(slot) = usize::try_from(app.get_patch())
                .ok()
                .and_then(|i| st.develop.edit.retouch.patches.get_mut(i))
            {
                *slot = moved;
            }
            app.window().request_redraw();
        });
    }
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_patch_dropped(move || {
            let mut st = state.borrow_mut();
            if st.develop.patch_drag.take().is_some() {
                develop_soon(&mut st, state.clone(), worker.clone(), app_weak.clone());
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use crate::ai::Engine;
    use crate::panel::viewport::ViewMap;
    use crate::testing::{press, retouch_state, window};
    use crate::{App, Shared};
    use greycard_edit::retouch::{Method as RetouchMethod, Patch};
    use slint::platform::Key;
    use slint::{ComponentHandle, Model};

    thread_local! {
        /// The UNets [`super::prepare_remove`] would have opened ahead.
        pub(super) static PREPARED: std::cell::RefCell<Vec<greycard_ai::remove::Steps>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    /// A develop landing for the state developing now, with which
    /// engine made each Fill.
    fn land(app: &App, state: &Rc<Shared>, engines: Vec<(u64, Engine)>) {
        land_with(
            app,
            state,
            crate::worker::FillReport {
                engines,
                ..Default::default()
            },
        );
    }

    /// [`land`], with the develop's report on its fills.
    fn land_with(app: &App, state: &Rc<Shared>, fills: crate::worker::FillReport) {
        let generation = state.borrow().develop.generation;
        crate::panel::deliver::deliver(
            app,
            crate::worker::Outcome::Developed {
                generation,
                turn: 0,
                kind: crate::finish::Source::SCENE,
                image: crate::worker::Developed::Halves(std::sync::Arc::new(
                    crate::worker::Halves {
                        width: 60,
                        height: 40,
                        pixels: Vec::new(),
                    },
                )),
                guide: std::sync::Arc::new(crate::finish::Guide::NONE),
                planes: None,
                white: crate::worker::WhiteBase::IDENTITY,
                seconds: 0.1,
                sharpen: None,
                sources: Vec::new(),
                learned: crate::worker::LearnedReport::Off,
                fills,
                settles: false,
            },
        );
    }

    fn save(app: &App, state: &Rc<Shared>) {
        let mut st = state.borrow_mut();
        let edit = crate::panel::edit::read_edit(app, &st.develop.edit, st.develop.target);
        crate::panel::edit::save_edit(&mut st, edit);
    }

    /// "Another" is on the row of a Fill the generative remove made
    /// and no other; it moves the seed on as a step of the history,
    /// which an undo takes back.
    #[test]
    fn another_moves_the_seed_on_through_the_history() {
        let app = window(1);
        let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
        app.invoke_select(0);
        {
            let mut st = state.borrow_mut();
            let fill = |id, remove| Patch {
                id,
                method: RetouchMethod::Fill,
                points: vec![[0.5, 0.5]],
                remove,
                ..Default::default()
            };
            st.develop.edit.retouch.patches = vec![fill(1, true), fill(2, false)];
        }
        save(&app, &state);
        land(&app, &state, vec![(1, Engine::Remove), (2, Engine::Lama)]);

        app.invoke_patch_changed(1);
        assert!(!app.get_patch_varies(), "LaMa's fill has no variations");
        app.invoke_patch_changed(0);
        assert!(app.get_patch_varies());

        let steps = state.borrow().sidecars[0].states();
        app.invoke_patch_another();
        assert_eq!(state.borrow().develop.edit.retouch.patches[0].seed, 1);
        assert_eq!(state.borrow().develop.edit.retouch.patches[1].seed, 0);
        save(&app, &state);
        assert_eq!(state.borrow().sidecars[0].states(), steps + 1);
        assert_eq!(
            state.borrow().sidecars[0].current().retouch.patches[0].seed,
            1
        );
        app.invoke_patch_another();
        save(&app, &state);
        assert_eq!(
            state.borrow().sidecars[0].current().retouch.patches[0].seed,
            2
        );

        app.invoke_undo();
        assert_eq!(state.borrow().develop.edit.retouch.patches[0].seed, 1);
        app.invoke_undo();
        assert_eq!(state.borrow().develop.edit.retouch.patches[0].seed, 0);

        // A Fill the remove was asked for but LaMa made (its window
        // past the remove's) has none either.
        land(&app, &state, vec![(1, Engine::Lama)]);
        app.invoke_patch_changed(0);
        assert!(!app.get_patch_varies());
    }

    /// The seed is kept in the sidecar, and a sidecar from before it
    /// reads as seed 0; at 0, and a patch LaMa makes, nothing new is
    /// written, so no picture kept under an older edit's key is lost.
    #[test]
    fn the_seed_round_trips_and_defaults_to_zero() {
        let mut edit = greycard_edit::Edit::default();
        edit.retouch.patches.push(Patch {
            id: 4,
            method: RetouchMethod::Fill,
            points: vec![[0.25, 0.5]],
            seed: 3,
            remove: true,
            ..Default::default()
        });
        let back = greycard_edit::Edit::from_json(&edit.to_json()).unwrap();
        assert_eq!(back.retouch.patches[0].seed, 3);
        assert!(back.retouch.patches[0].remove);
        assert_eq!(back, edit);

        let sidecar = greycard_edit::Sidecar {
            line: greycard_edit::Line::of(edit.clone(), 0).unwrap(),
            ..Default::default()
        };
        let read =
            greycard_edit::Sidecar::from_json(&sidecar.to_json(), &greycard_edit::Edit::default())
                .unwrap();
        assert_eq!(read.current().retouch.patches[0].seed, 3);

        edit.retouch.patches[0].seed = 0;
        edit.retouch.patches[0].remove = false;
        let json = edit.to_json();
        assert!(!json.contains("\"seed\""), "{json}");
        assert!(!json.contains("\"remove\""), "{json}");
        // As an older build wrote it.
        let old = json.replace("\"seed\":3,", "");
        let back = greycard_edit::Edit::from_json(&old).unwrap();
        assert_eq!(back.retouch.patches[0].seed, 0);
        assert!(!back.retouch.patches[0].remove);
    }

    /// The remove's model is offered with LaMa in hand, on WebGPU, once
    /// a session; never without WebGPU or LaMa, or with it in the store.
    #[test]
    fn the_remove_is_offered_once_with_webgpu_and_never_without() {
        use super::offers_remove;
        for have_fill in [false, true] {
            for have_remove in [false, true] {
                for webgpu in [false, true] {
                    for asked in [false, true] {
                        assert_eq!(
                            offers_remove(have_fill, have_remove, webgpu, asked),
                            have_fill && !have_remove && webgpu && !asked,
                            "{have_fill} {have_remove} {webgpu} {asked}"
                        );
                    }
                }
            }
        }

        // Through the panel, with LaMa in a store of its own.
        let dir = crate::testing::scratch_dir("remove-offer");
        let store = greycard_ai::Store::at(&dir);
        for f in greycard_ai::FILL.files {
            let path = store.path(&greycard_ai::FILL, f);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::File::create(&path)
                .unwrap()
                .set_len(f.bytes)
                .unwrap();
        }
        assert!(store.have(&greycard_ai::FILL));
        let fill = |app: &App| {
            app.invoke_retouch_toggled("Fill".into());
            assert_eq!(app.get_retouch_mode(), "Fill", "the tool is in hand");
            let offered = app.get_fetch_open();
            app.invoke_retouch_toggled("Fill".into());
            offered
        };
        let ran = greycard_ai::runtime::status().is_ok();

        // No WebGPU: never.
        crate::ai::set_test_webgpu(Some(false));
        let app = window(1);
        let (state, _worker) = retouch_state(&app);
        state.borrow_mut().develop.store = Some(store.clone());
        assert!(!fill(&app));
        assert!(!fill(&app));
        assert!(!state.borrow().sheets.remove_offered);

        // WebGPU: offered the first time, declined, and not again.
        crate::ai::set_test_webgpu(Some(true));
        let app = window(1);
        let (state, _worker) = retouch_state(&app);
        state.borrow_mut().develop.store = Some(store.clone());
        app.invoke_retouch_toggled("Fill".into());
        assert_eq!(app.get_retouch_mode(), "Fill");
        assert!(state.borrow().sheets.remove_offered);
        if ran {
            assert!(app.get_fetch_open());
            assert_eq!(
                state.borrow().sheets.fetch,
                Some(crate::Fetch::Model(&greycard_ai::REMOVE))
            );
            let mb = (greycard_ai::REMOVE.bytes() + 500_000) / 1_000_000;
            let text = app.get_fetch_text().to_string();
            assert!(text.contains(&format!("{mb} MB")), "{text}");
            assert!(app.get_fetch_text().contains("RAIL++-M"));
            app.invoke_fetch_answered(false);
            assert!(
                state
                    .borrow()
                    .sheets
                    .declined
                    .contains(&greycard_ai::REMOVE.id)
            );
            assert_eq!(
                app.get_retouch_mode(),
                "Fill",
                "declining keeps LaMa's Fill"
            );
            assert_eq!(app.get_status(), super::retouch_hint());
        }
        app.invoke_retouch_toggled("Fill".into());
        assert!(!fill(&app), "offered once");
        crate::ai::set_test_webgpu(None);
        crate::testing::remove_scratch(state, &dir);
    }

    /// The Fill's choice: shown with the Fill in hand, Best by default
    /// off unified memory; a choice made changes the chosen Fill (its
    /// name says Fast) and is what the next one drawn is made by; an
    /// option whose files are not here is greyed with the reason and
    /// takes no click; a card under the remove's need greys both removes
    /// with its figures and makes Patch the default; on unified memory
    /// the default is Fast.
    #[test]
    fn the_fill_choice_changes_the_patch_and_sticks_for_the_next() {
        use greycard_edit::retouch::FillChoice;
        let dir = crate::testing::scratch_dir("fill-choice");
        let store = greycard_ai::Store::at(&dir);
        let lay = |m: &greycard_ai::Model| {
            for f in m.files {
                let path = store.path(m, f);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::File::create(&path)
                    .unwrap()
                    .set_len(f.bytes)
                    .unwrap();
            }
        };
        lay(&greycard_ai::FILL);
        lay(&greycard_ai::REMOVE);
        lay(&greycard_ai::REMOVE_FAST);
        crate::ai::set_test_webgpu(Some(true));
        crate::ai::set_test_unified(Some(false));
        let why = |app: &App| -> Vec<String> {
            app.get_fill_why_not()
                .iter()
                .map(|w| w.to_string())
                .collect()
        };
        // A Fill's stroke, painted and made.
        let draw = |app: &App, x: f32| {
            app.invoke_place_pressed(x, 10.0, false);
            app.invoke_place_released();
            app.invoke_fill_generate();
        };

        let app = window(1);
        let (state, _worker) = retouch_state(&app);
        state.borrow_mut().develop.store = Some(store.clone());
        assert!(!app.get_fill_shown());
        app.invoke_retouch_toggled("Fill".into());
        assert!(app.get_fill_shown());
        assert_eq!(app.get_fill_choice(), "Best");
        assert_eq!(why(&app), ["", "", ""]);

        draw(&app, 10.0);
        let patch = |i: usize| state.borrow().develop.edit.retouch.patches[i].clone();
        assert_eq!(patch(0).fill_choice(), FillChoice::Best);

        // Chosen, and made Fast: another fill, and its name says so.
        app.invoke_patch_changed(0);
        app.invoke_fill_chosen("Fast".into());
        assert_eq!(patch(0).fill_choice(), FillChoice::Fast);
        assert_eq!(app.get_fill_choice(), "Fast");
        assert_eq!(app.get_patch_names().row_data(0).unwrap(), "Fill 1 (Fast)");
        // "Another" keeps it.
        let id = patch(0).id;
        state
            .borrow_mut()
            .develop
            .fill_engines
            .insert(id, crate::ai::Engine::Remove);
        app.invoke_patch_another();
        assert_eq!(patch(0).seed, 1);
        assert_eq!(patch(0).fill_choice(), FillChoice::Fast);

        // Sticky: the next one drawn is Fast too.
        app.invoke_patch_changed(-1);
        draw(&app, 30.0);
        assert_eq!(patch(1).fill_choice(), FillChoice::Fast);

        // Patch for a chosen one, and back to Best.
        app.invoke_patch_changed(1);
        app.invoke_fill_chosen("Patch".into());
        assert_eq!(patch(1).fill_choice(), FillChoice::Patch);
        app.invoke_fill_chosen("Best".into());
        assert_eq!(patch(1).fill_choice(), FillChoice::Best);
        assert_eq!(
            patch(0).fill_choice(),
            FillChoice::Fast,
            "only the chosen one"
        );

        // Without Fast's files: not greyed, since they can be had; a
        // click offers them and changes nothing yet.
        std::fs::remove_file(store.path(
            &greycard_ai::REMOVE_FAST,
            &greycard_ai::REMOVE_FAST.files[2],
        ))
        .unwrap();
        app.invoke_patch_changed(1);
        assert_eq!(why(&app), ["", "", ""]);
        app.invoke_fill_chosen("Fast".into());
        assert_eq!(patch(1).fill_choice(), FillChoice::Best);
        assert_eq!(app.get_fill_choice(), "Best");
        if greycard_ai::runtime::status().is_ok() {
            assert!(app.get_fetch_open());
            assert_eq!(
                state.borrow().sheets.fetch,
                Some(crate::Fetch::Model(&greycard_ai::REMOVE_FAST))
            );
            app.invoke_fetch_answered(false);
            assert_eq!(app.get_retouch_mode(), "Fill", "declining keeps the Fill");
        }
        // The next one asks for Best, the last taken.
        app.invoke_patch_changed(-1);
        draw(&app, 50.0);
        assert_eq!(patch(2).fill_choice(), FillChoice::Best);
        // No WebGPU: both removes greyed, and a Fill drawn is LaMa's.
        crate::ai::set_test_webgpu(Some(false));
        app.invoke_patch_changed(-1);
        assert_eq!(
            why(&app),
            ["", "Needs a GPU with WebGPU", "Needs a GPU with WebGPU"]
        );
        assert_eq!(app.get_fill_choice(), "Patch");
        draw(&app, 70.0);
        assert_eq!(patch(3).fill_choice(), FillChoice::Patch);
        crate::ai::set_test_webgpu(Some(true));

        // A 4 GB card: greyed as without WebGPU, with the need and the
        // card; a click on Best takes nothing, and a Fill drawn is
        // Patch's though Best was the last taken.
        crate::ai::set_test_card(Some(Some(4 << 30)));
        app.invoke_patch_changed(-1);
        let small = "Needs 6.3 GiB VRAM, 4.0 available. Use Patch.";
        assert_eq!(why(&app), ["", small, small]);
        assert_eq!(app.get_fill_choice(), "Patch");
        app.invoke_fill_chosen("Best".into());
        assert_eq!(app.get_fill_choice(), "Patch");
        assert_eq!(state.borrow().develop.fill_choice, Some(FillChoice::Best));
        draw(&app, 90.0);
        assert_eq!(patch(4).fill_choice(), FillChoice::Patch);
        // With nothing chosen yet, the default is Patch.
        let app3 = window(1);
        let (state3, _worker3) = retouch_state(&app3);
        state3.borrow_mut().develop.store = Some(store.clone());
        let haves = crate::ai::FillHaves::of(Some(&store));
        assert_eq!(
            super::sticky_fill(&state3.borrow(), haves),
            FillChoice::Patch
        );
        drop(state3);
        crate::ai::set_test_card(None);

        // On unified memory, before any choice, Fast where it can run.
        lay(&greycard_ai::REMOVE_FAST);
        crate::ai::set_test_unified(Some(true));
        let app2 = window(1);
        let (state2, _worker2) = retouch_state(&app2);
        state2.borrow_mut().develop.store = Some(store.clone());
        app2.invoke_retouch_toggled("Fill".into());
        assert_eq!(app2.get_fill_choice(), "Fast");
        // The Settings sheet's row is the same property and callback:
        // with nothing chosen, it sets the next one's.
        app2.invoke_fill_chosen("Patch".into());
        assert_eq!(app2.get_fill_choice(), "Patch");
        assert_eq!(state2.borrow().develop.fill_choice, Some(FillChoice::Patch));

        crate::ai::set_test_webgpu(None);
        crate::ai::set_test_unified(None);
        drop(state2);
        crate::testing::remove_scratch(state, &dir);
    }

    /// The remove's UNet is opened ahead the moment its Fill is taken
    /// in hand, and for the other remove when the choice moves with
    /// the Fill in hand; never for Heal or Clone, LaMa's Fill, a Fill
    /// put down, a stroke drawn, or a machine without WebGPU.
    #[test]
    fn the_unet_is_opened_ahead_when_the_fill_is_taken_in_hand_and_only_then() {
        use greycard_ai::remove::Steps;
        let dir = crate::testing::scratch_dir("fill-ahead");
        let store = greycard_ai::Store::at(&dir);
        for m in [
            &greycard_ai::FILL,
            &greycard_ai::REMOVE,
            &greycard_ai::REMOVE_FAST,
        ] {
            for f in m.files {
                let path = store.path(m, f);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::File::create(&path)
                    .unwrap()
                    .set_len(f.bytes)
                    .unwrap();
            }
        }
        crate::ai::set_test_webgpu(Some(true));
        crate::ai::set_test_unified(Some(false));
        let taken = || PREPARED.with(|p| std::mem::take(&mut *p.borrow_mut()));
        taken();

        let app = window(1);
        let (state, _worker) = retouch_state(&app);
        state.borrow_mut().develop.store = Some(store.clone());
        app.invoke_retouch_toggled("Heal".into());
        app.invoke_retouch_toggled("Clone".into());
        assert_eq!(taken(), [], "not for Heal or Clone");
        app.invoke_retouch_toggled("Fill".into());
        assert_eq!(taken(), [Steps::Euler25], "Best, in hand");
        app.invoke_place_pressed(10.0, 10.0, false);
        app.invoke_place_released();
        assert_eq!(taken(), [], "not again for a stroke");
        app.invoke_patch_changed(-1);
        app.invoke_fill_chosen("Fast".into());
        assert_eq!(taken(), [Steps::Lcm4], "the choice moved in hand");
        app.invoke_fill_chosen("Fast".into());
        app.invoke_fill_chosen("Patch".into());
        assert_eq!(taken(), [], "not for the same choice, or LaMa's");
        app.invoke_retouch_toggled("Fill".into());
        assert_eq!(app.get_retouch_mode(), "");
        app.invoke_fill_chosen("Best".into());
        assert_eq!(taken(), [], "not with the Fill put down");
        app.invoke_retouch_toggled("Fill".into());
        assert_eq!(taken(), [Steps::Euler25]);

        crate::ai::set_test_webgpu(Some(false));
        let app2 = window(1);
        let (state2, _worker2) = retouch_state(&app2);
        state2.borrow_mut().develop.store = Some(store.clone());
        app2.invoke_retouch_toggled("Fill".into());
        assert_eq!(app2.get_retouch_mode(), "Fill");
        assert_eq!(taken(), [], "not without WebGPU");

        crate::ai::set_test_webgpu(None);
        crate::ai::set_test_unified(None);
        drop(state2);
        crate::testing::remove_scratch(state, &dir);
    }

    /// A stroke just drawn does not stay selected: the sliders and the
    /// wheel go back to setting the brush for the next repair, and
    /// only choosing a repair from the list edits it again.
    #[test]
    fn changing_the_brush_size_after_a_stroke_leaves_the_stroke_alone() {
        let app = window(1);
        let (state, _worker) = retouch_state(&app);

        app.invoke_retouch_toggled("Heal".into());
        assert_eq!(app.get_retouch_mode(), "Heal");
        assert_eq!(app.get_patch(), -1, "the brush is in hand, nothing chosen");

        // A first stroke, drawn and released.
        app.invoke_place_pressed(10.0, 10.0, false);
        app.invoke_place_dragged(20.0, 10.0);
        app.invoke_place_released();
        assert_eq!(
            app.get_patch(),
            -1,
            "the stroke just drawn does not stay selected"
        );
        assert_eq!(state.borrow().develop.edit.retouch.patches.len(), 1);
        let first_radius = state.borrow().develop.edit.retouch.patches[0].radius;

        // The brush size changed for the next repair, with nothing
        // selected: the first stroke is untouched.
        app.set_patch_size(0.2);
        app.invoke_patch_edited();
        assert_eq!(
            state.borrow().develop.edit.retouch.patches[0].radius,
            first_radius,
            "a size change with nothing selected must not touch the last stroke"
        );

        // A second stroke takes the brush's new size.
        app.invoke_place_pressed(30.0, 10.0, false);
        app.invoke_place_dragged(40.0, 10.0);
        app.invoke_place_released();
        assert_eq!(state.borrow().develop.edit.retouch.patches.len(), 2);
        assert_eq!(state.borrow().develop.edit.retouch.patches[1].radius, 0.2);

        // Choosing the first stroke from the list selects it: the
        // sliders show its own size, and changing it now does edit
        // it, as choosing a repair has always done.
        app.invoke_patch_changed(0);
        assert_eq!(app.get_patch(), 0);
        assert_eq!(app.get_patch_size(), first_radius);
        app.set_patch_size(0.05);
        app.invoke_patch_edited();
        assert_eq!(state.borrow().develop.edit.retouch.patches[0].radius, 0.05);
        assert_eq!(
            state.borrow().develop.edit.retouch.patches[1].radius,
            0.2,
            "editing the first stroke leaves the second alone"
        );
    }

    /// Esc lets go of a repair chosen from the list, the same way a
    /// click on the empty picture does (both fire `patch-changed(-1)`
    /// in app.slint).
    #[test]
    fn escape_lets_go_of_a_chosen_repair() {
        let app = window(1);
        let (state, _worker) = retouch_state(&app);

        app.invoke_retouch_toggled("Heal".into());
        app.invoke_place_pressed(10.0, 10.0, false);
        app.invoke_place_released();
        assert_eq!(state.borrow().develop.edit.retouch.patches.len(), 1);
        assert_eq!(app.get_patch(), -1);

        app.invoke_patch_changed(0);
        assert_eq!(app.get_patch(), 0, "chosen from the list");
        press(&app, Key::Escape);
        assert_eq!(app.get_patch(), -1, "Esc lets go of it");
    }

    /// Putting the repair tool down takes its hint off the status line,
    /// and leaves whatever has been written over it: a fill at work
    /// keeps its word there, by the Fill button, a change of tab, or
    /// Esc.
    #[test]
    fn putting_the_repair_down_leaves_what_replaced_its_hint() {
        let dir = crate::testing::scratch_dir("drop-hint");
        let store = greycard_ai::Store::at(&dir);
        for f in greycard_ai::FILL.files {
            let path = store.path(&greycard_ai::FILL, f);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::File::create(&path)
                .unwrap()
                .set_len(f.bytes)
                .unwrap();
        }
        crate::ai::set_test_webgpu(Some(false));
        let app = window(1);
        let (state, _worker) = retouch_state(&app);
        state.borrow_mut().develop.store = Some(store);
        let filling = "developing... the fill model is at work on Fill 3";
        type Down = fn(&App);
        let downs: [(&str, Down); 3] = [
            ("button", |app| app.invoke_retouch_toggled("Fill".into())),
            ("tab", |app| app.invoke_tab_changed("Develop".into())),
            ("Esc", |app| app.invoke_stop_placing()),
        ];
        for (how, down) in downs {
            app.set_panel_tab("Retouch".into());
            app.invoke_retouch_toggled("Fill".into());
            assert_eq!(app.get_retouch_mode(), "Fill", "{how}");
            assert_eq!(app.get_status(), super::retouch_hint(), "{how}");
            down(&app);
            assert_eq!(app.get_retouch_mode(), "", "{how}");
            assert_eq!(app.get_status(), "", "{how}: the hint goes");

            app.set_panel_tab("Retouch".into());
            app.invoke_retouch_toggled("Fill".into());
            app.set_status(filling.into());
            down(&app);
            assert_eq!(app.get_retouch_mode(), "", "{how}");
            assert_eq!(app.get_status(), filling, "{how}: the fill's word stays");
        }
        crate::ai::set_test_webgpu(None);
        crate::testing::remove_scratch(state, &dir);
    }

    /// A straightened frame with Clone in hand and a sourced patch
    /// chosen: before its develop lands the source has no size, and
    /// the patch's handles and outlines are not drawn rather than
    /// drawn through NaN; once it has one, they are, and finite.
    #[test]
    fn a_straightened_frames_patch_handles_wait_for_its_size() {
        let app = window(1);
        let (state, _worker) = retouch_state(&app);
        {
            let mut st = state.borrow_mut();
            st.develop.source_size = (0, 0);
            st.develop.zoom = 1.0;
            st.develop.edit.geometry.angle = 3.0;
            st.develop.retouching = Some(RetouchMethod::Clone);
            st.develop.edit.retouch.patches = vec![Patch {
                id: 1,
                method: RetouchMethod::Clone,
                points: vec![[0.4, 0.4]],
                source: Some([0.1, 0.05]),
                radius: 0.05,
                feather: 0.3,
                ..Default::default()
            }];
            crate::panel::edit::show_edit(&st, &st.develop.edit, &app, None);
            super::show_patches(&st, &st.develop.edit, &app);
        }
        assert_eq!(app.get_geo_angle(), 3.0);
        app.set_panel_tab("Retouch".into());
        app.set_patch(0);
        let drawn = || {
            let mut st = state.borrow_mut();
            let edit = st.develop.edit.clone();
            let handles = super::patch_handles(&st, &app, &edit);
            (handles, super::shown_outlines(&mut st, &app, &edit))
        };
        let (handles, (edge, feather)) = drawn();
        assert!(handles.is_empty(), "no handles on a source of no size");
        assert!(edge.is_empty() && feather.is_empty());
        {
            let mut st = state.borrow_mut();
            st.develop.source_size = (400, 300);
            st.develop.image_size = (400, 300);
        }
        let (handles, (edge, _)) = drawn();
        assert_eq!(handles.len(), 2, "its center and its source");
        assert!(handles.iter().all(|p| p.x.is_finite() && p.y.is_finite()));
        assert!(!edge.is_empty() && !edge.contains("NaN"));
    }

    /// A heal's or clone's source is outlined as its destination is,
    /// moved by the offset, under a zoom and a rotation, for a spot and
    /// for a brushed stroke; the dots stay where they were, and a Fill,
    /// which has no source, draws none.
    #[test]
    fn a_source_is_outlined_as_the_destination_is_moved_by_the_offset() {
        let app = window(1);
        let (state, _worker) = retouch_state(&app);
        let offset = [0.2, 0.1];
        let spot = |id| Patch {
            id,
            method: RetouchMethod::Clone,
            points: vec![[0.3, 0.4]],
            source: Some(offset),
            radius: 0.05,
            feather: 0.3,
            ..Default::default()
        };
        let brushed = |id| Patch {
            id,
            method: RetouchMethod::Heal,
            points: vec![[0.2, 0.3], [0.3, 0.35], [0.4, 0.3]],
            source: Some(offset),
            radius: 0.04,
            ..Default::default()
        };
        {
            let mut st = state.borrow_mut();
            st.develop.source_size = (400, 300);
            st.develop.image_size = (400, 300);
            st.develop.zoom = 2.0;
            st.develop.edit.geometry.angle = 5.0;
            st.develop.retouching = Some(RetouchMethod::Clone);
            let fill = Patch {
                id: 3,
                method: RetouchMethod::Fill,
                points: vec![[0.5, 0.5]],
                radius: 0.05,
                ..Default::default()
            };
            st.develop.edit.retouch.patches = vec![spot(1), brushed(2), fill];
            crate::panel::edit::show_edit(&st, &st.develop.edit, &app, None);
            super::show_patches(&st, &st.develop.edit, &app);
        }
        app.set_panel_tab("Retouch".into());
        for i in 0..2 {
            app.set_patch(i);
            let (from, handles, want, destination) = {
                let mut st = state.borrow_mut();
                let edit = st.develop.edit.clone();
                let map = ViewMap::of(&st, &app);
                let p = &edit.retouch.patches[i as usize];
                // The reference: the same patch with its points moved,
                // as a patch of its own, outlined as any is.
                let mut moved = p.clone();
                moved.source = None;
                let mut strokes = moved.stroke_list();
                for k in &mut strokes {
                    for q in &mut k.points {
                        *q = [q[0] + offset[0], q[1] + offset[1]];
                    }
                }
                moved.set_strokes(strokes);
                let want = super::patch_outlines(&mut None, &moved, &map).0;
                let destination = super::patch_outlines(&mut None, p, &map).0;
                let handles = super::patch_handles(&st, &app, &edit);
                (
                    super::source_outline(&mut st, &app, &edit),
                    handles,
                    want,
                    destination,
                )
            };
            assert!(!from.is_empty() && !from.contains("NaN"), "patch {i}");
            // The contour walks its grid from a corner, so the same shape
            // shifted by other than a cell can start elsewhere and round
            // a tie the other way. Compare the geometry, not the text.
            let pts = |s: &str| {
                let n: Vec<f32> = s
                    .split(|c: char| !c.is_ascii_digit() && c != '.' && c != '-')
                    .filter(|w| !w.is_empty())
                    .map(|w| w.parse().unwrap())
                    .collect();
                let mut p: Vec<(i32, i32)> = n
                    .chunks(2)
                    .map(|q| ((q[0] * 10.0) as i32, (q[1] * 10.0) as i32))
                    .collect();
                p.sort();
                p.dedup();
                p
            };
            let want = pts(&want);
            let got = pts(&from);
            assert_eq!(got.len(), want.len(), "patch {i}: same outline");
            assert!(
                got.iter()
                    .zip(&want)
                    .all(|(a, b)| (a.0 - b.0).abs() <= 1 && (a.1 - b.1).abs() <= 1),
                "patch {i}: destination plus the offset"
            );
            assert_ne!(
                pts(&from),
                pts(&destination),
                "patch {i}: not on the destination"
            );
            // The dot is where it was: the source's center on the view.
            let st = state.borrow();
            let map = ViewMap::of(&st, &app);
            let c = st.develop.edit.retouch.patches[i as usize].center();
            let at = map.to_view(c[0] + offset[0], c[1] + offset[1]);
            assert_eq!(handles.len(), 2, "patch {i}");
            assert_eq!((handles[1].x, handles[1].y), at, "patch {i}: the dot");
        }
        app.set_patch(2);
        let mut st = state.borrow_mut();
        let edit = st.develop.edit.clone();
        assert!(super::source_outline(&mut st, &app, &edit).is_empty());
        // Not drawn when Retouch is not the open section.
        drop(st);
        app.set_patch(0);
        app.set_panel_tab("Color".into());
        let mut st = state.borrow_mut();
        let edit = st.develop.edit.clone();
        assert!(super::source_outline(&mut st, &app, &edit).is_empty());
    }

    /// A patch's row under the pointer draws that patch's outline as
    /// the chosen one's is drawn, beside it; leaving the row takes it
    /// off. The chosen patch is as it was.
    #[test]
    fn a_hovered_patchs_row_draws_its_outline() {
        use slint::platform::WindowEvent;
        let app = window(1);
        let (state, _worker) = retouch_state(&app);
        {
            let mut st = state.borrow_mut();
            st.develop.source_size = (400, 300);
            st.develop.image_size = (400, 300);
            st.develop.zoom = 1.0;
            let heal = |id, u| Patch {
                id,
                method: RetouchMethod::Heal,
                points: vec![[u, 0.4]],
                radius: 0.05,
                feather: 0.3,
                ..Default::default()
            };
            st.develop.edit.retouch.patches = vec![heal(1, 0.3), heal(2, 0.7)];
            super::show_patches(&st, &st.develop.edit, &app);
        }
        app.set_panel_tab("Retouch".into());
        app.set_patch(0);
        let outlines = || {
            let mut st = state.borrow_mut();
            let edit = st.develop.edit.clone();
            super::shown_outlines(&mut st, &app, &edit)
        };
        let (chosen, chosen_feather) = outlines();
        assert!(!chosen.is_empty() && !chosen_feather.is_empty());
        // The second patch's row, keyed by its place.
        let (p, size) = crate::testing::by_key(&app, "RetouchSection::prow", 1);
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(p.x + size.width / 2.0, p.y + size.height / 2.0),
        });
        assert_eq!(app.get_patch_lit(), 1, "the row under the pointer");
        let (edge, feather) = outlines();
        let alone = {
            let st = state.borrow();
            let map = crate::panel::viewport::ViewMap::of(&st, &app);
            super::patch_outlines(&mut None, &st.develop.edit.retouch.patches[1], &map)
        };
        assert_eq!(
            edge,
            format!("{chosen}{}", alone.0),
            "the chosen one's and the hovered one's"
        );
        assert_eq!(feather, format!("{chosen_feather}{}", alone.1));
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(0.0, 0.0),
        });
        assert_eq!(app.get_patch_lit(), -1);
        // The whole row counts: the chosen row's bin too.
        let (p, size) = crate::testing::by_key(&app, "RetouchSection::patch-bin", 0);
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(p.x + size.width / 2.0, p.y + size.height / 2.0),
        });
        assert_eq!(app.get_patch_lit(), 0, "on the bin");
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(0.0, 0.0),
        });
        assert_eq!(
            outlines(),
            (chosen, chosen_feather),
            "left: the chosen one's alone"
        );
        assert_eq!(app.get_patch(), 0, "the chosen patch as it was");
    }

    /// A develop that leaves fills for the worker outlines them, dimmed,
    /// on any tab, and readies the status line's bar, which the fill's
    /// steps then fill; the develop that leaves none takes both off. A
    /// step of a develop left behind moves nothing.
    #[test]
    fn fills_still_to_come_are_outlined_and_their_steps_counted() {
        use crate::worker::{FillReport, Outcome};
        let app = window(1);
        let (state, _worker) = retouch_state(&app);
        {
            let mut st = state.borrow_mut();
            st.develop.source_size = (400, 300);
            st.develop.image_size = (400, 300);
            st.develop.zoom = 1.0;
            let fill = |id, u| Patch {
                id,
                method: RetouchMethod::Fill,
                points: vec![[u, 0.4]],
                radius: 0.05,
                ..Default::default()
            };
            st.develop.edit.retouch.patches = vec![fill(1, 0.3), fill(2, 0.7)];
        }
        app.set_panel_tab("Color".into());
        let waiting = || {
            let mut st = state.borrow_mut();
            let edit = st.develop.edit.clone();
            super::pending_outlines(&mut st, &app, &edit)
        };
        assert_eq!(waiting(), "");
        land_with(
            &app,
            &state,
            FillReport {
                pending: vec![2],
                ..Default::default()
            },
        );
        assert_eq!(app.get_fill_fraction(), 0.0);
        let alone = {
            let st = state.borrow();
            let map = crate::panel::viewport::ViewMap::of(&st, &app);
            super::patch_outlines(&mut None, &st.develop.edit.retouch.patches[1], &map).0
        };
        assert!(!alone.is_empty());
        assert_eq!(waiting(), alone, "the one to come, off the Retouch tab");
        let generation = state.borrow().develop.generation;
        let step = |generation, step| {
            crate::panel::deliver::deliver(
                &app,
                Outcome::FillStep {
                    generation,
                    step,
                    of: 24,
                },
            )
        };
        step(generation, 12);
        assert_eq!(app.get_fill_fraction(), 0.5);
        step(generation + 1, 24);
        assert_eq!(app.get_fill_fraction(), 0.5, "another develop's");
        land_with(&app, &state, FillReport::default());
        assert_eq!(app.get_fill_fraction(), -1.0);
        assert_eq!(waiting(), "");
    }

    /// Escape puts a repair tool down as its button does; a patch half
    /// drawn goes first, as a chosen one is let go of first.
    #[test]
    fn escape_puts_a_repair_tool_down() {
        let app = window(1);
        let (state, _worker) = retouch_state(&app);
        let patches = || state.borrow().develop.edit.retouch.patches.len();
        for tool in ["Heal", "Clone"] {
            app.invoke_retouch_toggled(tool.into());
            assert_eq!(app.get_retouch_mode(), tool);
            press(&app, Key::Escape);
            assert_eq!(app.get_retouch_mode(), "", "{tool} still in hand");
            assert!(state.borrow().develop.retouching.is_none());
        }
        // Escape mid-stroke: the press's patch is not left behind.
        app.invoke_retouch_toggled("Heal".into());
        app.invoke_place_pressed(600.0, 400.0, false);
        app.invoke_place_dragged(640.0, 420.0);
        assert_eq!(patches(), 1, "the press began a patch");
        press(&app, Key::Escape);
        app.invoke_place_released();
        assert_eq!(patches(), 0, "a stray patch");
        assert_eq!(app.get_patch(), -1);
        assert_eq!(app.get_retouch_mode(), "Heal");
        press(&app, Key::Escape);
        assert_eq!(app.get_retouch_mode(), "");
    }
}
