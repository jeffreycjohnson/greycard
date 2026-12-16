//! The viewport's shader compiled for the kind of edit: a variant of
//! `viewport.wgsl` leaves out the parts the edit's draw never runs,
//! the look table, AgX, the masks and the rest, so a default edit's
//! frame is not paid for in code it skips.
//!
//! The parts are marked in the source by lines of their own,
//! `// #if NAME` and `// #endif`, which WGSL reads as comments: the
//! full shader is the file as it stands, every part in,
//! and it stays the reference and the fallback. A variant drops the
//! lines of each part it leaves out. We compose the source rather than
//! use WGSL's `override` constants: naga resolves an override to a
//! constant but keeps both arms of a branch on it (`process_overrides`
//! in naga 30 rewrites the expressions and leaves the statements, and
//! the SPIR-V writer emits a conditional branch on the constant), so
//! what is left out would be up to each driver.
//!
//! A part's bit is set by what the draw's parameters say (`Params::
//! features` in `draw`), and only where the shader's own test of the
//! same values could not enter it: leaving it out changes nothing,
//! and the picture is the full shader's to the bit.
//!
//! When they are built is the renderer's caller's choice
//! ([`VariantBuild`]). The window builds each when a draw first wants
//! it, off the frame path (on lavapipe the full shader's pipeline takes
//! about 230 ms to build, a default edit's variant about 60), and keeps
//! a few at most; until one is built, the draw goes through the full
//! pipeline.

use std::sync::mpsc;

use greycard_gpu::wgpu as gpu;

/// The parts of the shader a draw may run, a bit each.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Features(u16);

impl std::fmt::Debug for Features {
    /// The parts' names, for the log.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<&str> = Self::NAMES
            .iter()
            .filter(|(_, part)| self.contains(*part))
            .map(|(name, _)| *name)
            .collect();
        write!(f, "[{}]", names.join(" "))
    }
}

impl Features {
    /// The masks: their weights, their range sample, their Detail and
    /// Sharpen, and their own curves.
    pub const MASKS: Features = Features(1);
    /// The Oklab pass of the mixer, the vibrance and saturation, the
    /// black and white, and the tint.
    pub const OKLAB: Features = Features(1 << 1);
    /// The black and white's conversion and its wide mean.
    pub const BW: Features = Features(1 << 2);
    /// The color curves.
    pub const SHADE: Features = Features(1 << 3);
    /// The look table.
    pub const LOOK: Features = Features(1 << 4);
    /// AgX, its look table read, and its output rail.
    pub const AGX: Features = Features(1 << 5);
    /// The camera profile's tone curve.
    pub const PROFILE: Features = Features(1 << 6);
    /// The output's gamut op, which every curve but AgX ends in.
    pub const GAMUT: Features = Features(1 << 7);
    /// The output sharpen's last pass.
    pub const OSHARP: Features = Features(1 << 8);
    /// The grain.
    pub const GRAIN: Features = Features(1 << 9);

    /// Every part: the full shader.
    pub const ALL: Features = Features((1 << 10) - 1);
    pub const NONE: Features = Features(0);

    /// Each part's name in the source's markers.
    pub const NAMES: [(&'static str, Features); 10] = [
        ("MASKS", Self::MASKS),
        ("OKLAB", Self::OKLAB),
        ("BW", Self::BW),
        ("SHADE", Self::SHADE),
        ("LOOK", Self::LOOK),
        ("AGX", Self::AGX),
        ("PROFILE", Self::PROFILE),
        ("GAMUT", Self::GAMUT),
        ("OSHARP", Self::OSHARP),
        ("GRAIN", Self::GRAIN),
    ];

    pub fn contains(self, other: Features) -> bool {
        self.0 & other.0 == other.0
    }

    pub fn with(self, other: Features, on: bool) -> Features {
        if on { Features(self.0 | other.0) } else { self }
    }

    fn named(name: &str) -> Features {
        Self::NAMES
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, f)| *f)
            .unwrap_or_else(|| panic!("the viewport shader marks an unknown part, {name}"))
    }
}

impl std::ops::BitOr for Features {
    type Output = Features;
    fn bitor(self, other: Features) -> Features {
        Features(self.0 | other.0)
    }
}

/// `wgsl` with the parts `features` leaves out taken away: the lines
/// between a part's `// #if NAME` and its `// #endif` where its bit is
/// off. The markers themselves stay, as comments. Panics on a marker
/// out of place, which the tests find for every variant.
pub(crate) fn specialize(wgsl: &str, features: Features) -> String {
    let mut out = String::with_capacity(wgsl.len());
    // Whether each open part's lines are kept.
    let mut open: Vec<bool> = Vec::new();
    for line in wgsl.split_inclusive('\n') {
        let marker = line.trim();
        let kept = open.iter().all(|k| *k);
        if let Some(name) = marker.strip_prefix("// #if ") {
            open.push(features.contains(Features::named(name.trim())));
        } else if marker == "// #endif" {
            open.pop().expect("an #endif outside a part");
        } else if !kept {
            continue;
        }
        out.push_str(line);
    }
    assert!(open.is_empty(), "a part left open at the end");
    out
}

/// Whether a variant of `features` draws the full shader's picture on
/// `backend`. With the look table, a profile's curve, and the gamut op
/// together the shader walks the gamut three times, and Metal's
/// compiler, under the fast math wgpu leaves on, gets such a variant
/// wrong: some pixels black, up to 250 levels from the full shader,
/// which it compiles right (found on an M3 Max; the same tests failed
/// on an M4, issue 620). With any of the three left out it is right,
/// and no rewrite of the walk we tried helped.
pub(crate) fn sound(backend: gpu::Backend, features: Features) -> bool {
    let thrice = Features::LOOK | Features::PROFILE | Features::GAMUT;
    backend != gpu::Backend::Metal || !features.contains(thrice)
}

/// How many variants are kept built at once, the full pipeline aside:
/// a session moves among a few kinds of edit, and each is a pipeline
/// the driver holds.
pub(crate) const MOST_KEPT: usize = 6;

/// When the renderer builds the shader's variants, the caller's
/// choice ([`super::Renderer::set_variant_build`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VariantBuild {
    /// Never: every draw goes through the full shader.
    Off,
    /// On a thread of their own when a draw first wants one, the full
    /// shader drawing until it is built: the window's.
    Behind,
    /// At the draw that first wants one, which waits for it: every
    /// draw after the first of its kind goes through its variant,
    /// whatever the timing.
    AtOnce,
    /// [`Self::AtOnce`], and each draw through a variant drawn through
    /// the full shader as well, the two compared byte for byte at the
    /// next read back and when the renderer goes
    /// (`Renderer::check_variants`): this crate's tests, so every draw
    /// they make holds its variant to the full shader.
    #[cfg(test)]
    Checked,
}

/// The variants built and on their way, and what they are built from.
pub(crate) struct Variants {
    wgsl: String,
    layout: gpu::PipelineLayout,
    pub build: VariantBuild,
    /// Draws asked for so far, the clock the kept ones are aged by.
    asked: u64,
    /// Built, with when each was last asked for.
    kept: Vec<(Features, gpu::RenderPipeline, u64)>,
    /// The one on its way, if any.
    coming: Option<Coming>,
    /// Those whose build failed, never asked for again.
    failed: Vec<Features>,
    /// The parts the last draw ran, and whether it went through their
    /// variant.
    #[cfg(test)]
    pub last: Option<(Features, bool)>,
}

/// A variant on its way: when it was asked for, and its thread, joined
/// when it arrives or the renderer goes.
struct Coming {
    features: Features,
    asked: u64,
    made: mpsc::Receiver<Option<gpu::RenderPipeline>>,
    thread: std::thread::JoinHandle<()>,
}

impl Variants {
    pub fn new(wgsl: &str, layout: &gpu::PipelineLayout, build: VariantBuild) -> Self {
        Variants {
            wgsl: wgsl.to_string(),
            layout: layout.clone(),
            build,
            asked: 0,
            kept: Vec::new(),
            coming: None,
            failed: Vec::new(),
            #[cfg(test)]
            last: None,
        }
    }

    /// Whether `features` is built.
    #[cfg(test)]
    pub fn holds(&self, features: Features) -> bool {
        self.kept.iter().any(|(f, ..)| *f == features)
    }

    /// How many are built.
    #[cfg(test)]
    pub fn built(&self) -> usize {
        self.kept.len()
    }

    /// The pipeline for a draw that runs `features`: its variant where
    /// that is built, else the full one, `full`, with the variant's
    /// build started; and whether it is the variant.
    pub fn pipeline(
        &mut self,
        device: &gpu::Device,
        features: Features,
        full: &gpu::RenderPipeline,
    ) -> (gpu::RenderPipeline, bool) {
        let chosen = self.choose(device, features);
        #[cfg(test)]
        {
            self.last = Some((features, chosen.is_some()));
        }
        match chosen {
            Some(p) => (p, true),
            None => (full.clone(), false),
        }
    }

    fn choose(&mut self, device: &gpu::Device, features: Features) -> Option<gpu::RenderPipeline> {
        if self.build == VariantBuild::Off
            || features == Features::ALL
            || !sound(device.adapter_info().backend, features)
        {
            return None;
        }
        self.asked += 1;
        self.take_arrived();
        if let Some(kept) = self.kept.iter_mut().find(|(f, ..)| *f == features) {
            kept.2 = self.asked;
            return Some(kept.1.clone());
        }
        if self.failed.contains(&features) {
            return None;
        }
        if self.build == VariantBuild::Behind {
            if self.coming.is_none() {
                let (tx, rx) = mpsc::channel();
                let (device, wgsl, layout) =
                    (device.clone(), self.wgsl.clone(), self.layout.clone());
                let spawned = std::thread::Builder::new()
                    .name("viewport variant".into())
                    .spawn(move || {
                        let _ = tx.send(build(&device, &wgsl, &layout, features));
                    });
                if let Ok(thread) = spawned {
                    self.coming = Some(Coming {
                        features,
                        asked: self.asked,
                        made: rx,
                        thread,
                    });
                }
            }
            return None;
        }
        let made = build(device, &self.wgsl, &self.layout, features);
        self.keep(features, self.asked, made);
        self.kept
            .iter()
            .find(|(f, ..)| *f == features)
            .map(|(_, p, _)| p.clone())
    }

    /// Keep the variant on its way if it has arrived.
    fn take_arrived(&mut self) {
        let Some(coming) = &self.coming else {
            return;
        };
        let made = match coming.made.try_recv() {
            Ok(made) => made,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => None,
        };
        let coming = self.coming.take().expect("on its way");
        let _ = coming.thread.join();
        self.keep(coming.features, coming.asked, made);
    }

    /// Keep `made`, last asked for at `asked`, in place of the one kept
    /// longest unasked for when there is no room; not in place of one
    /// asked for since, which a build that came late would otherwise
    /// push out.
    fn keep(&mut self, features: Features, asked: u64, made: Option<gpu::RenderPipeline>) {
        let Some(pipeline) = made else {
            self.failed.push(features);
            return;
        };
        // A checked renderer keeps them all: a test that runs through
        // many kinds of edit would otherwise build them over and over.
        #[cfg(test)]
        let unbounded = self.build == VariantBuild::Checked;
        #[cfg(not(test))]
        let unbounded = false;
        if self.kept.len() >= MOST_KEPT && !unbounded {
            let (oldest, at) = self
                .kept
                .iter()
                .enumerate()
                .min_by_key(|(_, (.., at))| *at)
                .map(|(i, (.., at))| (i, *at))
                .expect("kept is full");
            if at > asked {
                return;
            }
            self.kept.remove(oldest);
        }
        self.kept.push((features, pipeline, asked));
    }
}

impl Drop for Variants {
    /// A build still on its way is waited for, one variant's compile at
    /// most, rather than left inside the driver while the device and
    /// the process go.
    fn drop(&mut self) {
        if let Some(coming) = self.coming.take() {
            let _ = coming.thread.join();
        }
    }
}

/// The pipeline of `wgsl` specialized to `features`, with the full
/// one's layout and target; none where the device refused it, which
/// goes to the log.
pub(super) fn build(
    device: &gpu::Device,
    wgsl: &str,
    layout: &gpu::PipelineLayout,
    features: Features,
) -> Option<gpu::RenderPipeline> {
    let started = std::time::Instant::now();
    let scope = device.push_error_scope(gpu::ErrorFilter::Validation);
    let shader = device.create_shader_module(gpu::ShaderModuleDescriptor {
        label: Some("viewport variant"),
        source: gpu::ShaderSource::Wgsl(specialize(wgsl, features).into()),
    });
    let pipeline = super::viewport_pipeline(device, layout, &shader, "viewport variant");
    if let Some(e) = pollster::block_on(scope.pop()) {
        tracing::warn!("viewport: the shader's variant {features:?} was refused, drawn whole: {e}");
        return None;
    }
    tracing::info!(
        "viewport: the shader's variant {features:?} built in {:.0} ms",
        started.elapsed().as_secs_f64() * 1e3
    );
    Some(pipeline)
}

/// A variant's draw against the full shader's, in a test. The two are
/// one arithmetic, and on the cards we develop on they are the same
/// bytes. A driver is free to compile them apart (a multiply and an
/// add fused in one and not the other), which Mesa 25's lavapipe does
/// on a handful of pixels: a value on a rounding edge lands a level
/// either side. So a byte may differ by one level, and one byte in a
/// hundred at most; a part left out or put in wrongly moves far more
/// than that. The wide mean held in its texture against the mean worked
/// out per pixel (§802) meets the same rounding on Metal.
#[cfg(test)]
pub(crate) fn assert_the_same_picture(drawn: &[u8], full: &[u8], what: &str) {
    assert_eq!(drawn.len(), full.len(), "{what}: another size");
    let (mut differ, mut worst) = (0usize, 0u8);
    for (a, b) in drawn.iter().zip(full) {
        let d = a.abs_diff(*b);
        if d > 0 {
            differ += 1;
            worst = worst.max(d);
        }
    }
    assert!(
        worst <= 1 && differ * 100 <= drawn.len(),
        "{what}: {differ} of {} bytes differ, by {worst} levels at most",
        drawn.len()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Metal draws the look table, a profile's curve, and the gamut op
    /// together through the full shader, whatever else is on; any two of
    /// them, and every other backend, through the variant (issue 620).
    #[test]
    fn only_metal_and_only_the_three_together_go_without_a_variant() {
        use gpu::Backend;
        let parts = [Features::LOOK, Features::PROFILE, Features::GAMUT];
        let all = parts[0] | parts[1] | parts[2];
        for with in [Features::NONE, Features::MASKS | Features::GRAIN] {
            assert!(!sound(Backend::Metal, all | with));
            for backend in [Backend::Vulkan, Backend::Dx12, Backend::Gl] {
                assert!(sound(backend, all | with), "{backend:?}");
            }
            for out in 0..3 {
                let two = parts[(out + 1) % 3] | parts[(out + 2) % 3];
                assert!(sound(Backend::Metal, two | with), "{two:?}");
            }
        }
    }

    /// With every place taken, a build asked for before each kept one
    /// was last asked for is let go when it arrives, and one asked for
    /// after the oldest takes that one's place.
    #[test]
    fn a_late_build_pushes_out_nothing_asked_for_since() {
        let Some((device, queue)) = crate::testing::device("the variants' ageing") else {
            return;
        };
        let renderer = super::super::Renderer::new(&device, &queue);
        let layout = device.create_pipeline_layout(&gpu::PipelineLayoutDescriptor {
            bind_group_layouts: &[Some(&renderer.layout)],
            ..Default::default()
        });
        let made = || Some(renderer.pipeline.clone());
        let mut variants = Variants::new("", &layout, VariantBuild::AtOnce);
        for i in 0..MOST_KEPT {
            variants.keep(Features(1 << i), 2 + i as u64, made());
        }
        variants.keep(Features(1 << 9), 1, made());
        assert!(!variants.holds(Features(1 << 9)));
        assert_eq!(variants.built(), MOST_KEPT);
        variants.keep(Features(1 << 8), 3, made());
        assert!(variants.holds(Features(1 << 8)));
        assert!(!variants.holds(Features(1)));
        assert_eq!(variants.built(), MOST_KEPT);
    }
}
