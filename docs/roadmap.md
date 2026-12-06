# Roadmap

Ticked items move to `docs/changelog.md` under their version, so this
file only holds what is not done. One line an item, the notes section in
brackets, and for a blocked item what it waits on and nothing more;
the reasoning lives in `docs/notes.md`.

## Bugs

- [ ] On Metal the window parts from the CPU by up to 33 levels at one
      to five pixels of the parity sweep's small frames, each with
      Black & White, a look table, and masks; skipping Light, the
      point curves, or Black & White clears it. Real frames stay
      within a level. Find the stage on a Mac
- [ ] The GPU AMaZE is not the same twice on a real card: on an RTX
      5070 Ti two runs of one build match on 1035 of 1698 outputs,
      the differences at x mod 128 in 32 to 63, within the tests'
      tolerance; bit-exact on the software device. Look for a race
      or an unset read at the tile columns
- [ ] A Mac's tagged window (§816), not yet run: System on an sRGB
      display, and a window moved to a second display
- [ ] A Mac window closed full screen with no folder to reopen comes
      back windowed: the open dialog and the full-screen restore
      fire together
- [ ] On a Mac at 105% scale a glyph of a centered label sits a pixel
      off its row (`text_pixel_grid`), drawn with the system's face
- [ ] CI's Mac leg requires no GPU, so the viewport's tests have
      never run on Metal there
- [ ] Homebrew's cask (homebrew-cask, `greycard`) reads each release:
      the DMGs' names, the app's name, and the minimum macOS are its
      contract, and a raised minimum needs the cask edited by hand.
      See that its bot bumps it at 0.14.0
- [ ] The text fix (§773, issue 271) seen on a Windows machine, then
      `GREYCARD_TEXT_SNAP` removed; the fix reported to Slint, and the
      copy under `vendor/` dropped when a release carries it
- [ ] The editor's window stops drawing on GNOME Wayland after
      sitting covered on another monitor, while clicks go on being
      handled, and comes back minutes later: winit 0.30 waits on a
      frame callback mutter does not send. The log names the stall
      (`window: a press ... no frame since`). A winit patch that
      redraws a window whose callback is held back is on a branch; it
      needs a hosted fork, the notices, a review, and its report
      upstream
- [ ] A second stall under the same patch: mutter 51 never applies a
      commit carrying `wp_commit_timer_v1.set_timestamp` until
      something else repaints, reproduced with a small C client, and
      seen for 51 s on NVIDIA with explicit sync. Waits on the report
      to mutter, and a run with `__NV_DISABLE_EXPLICIT_SYNC=1`
- [ ] Slint asks the card for every feature it has, so wgpu warns of
      `MAPPABLE_PRIMARY_BUFFERS` at every start; ask only for what we
      use, upstream in Slint
- [ ] A sidecar of many snapshots or versions still costs a whole
      edit each at read, as its history did before §757; no cap, since
      a user can have many of either
- [ ] The join's fuzz target run under libFuzzer: only its checks
      have run, over mutated pairs in a test (§757)
- [ ] The Back up sheet says "N frames already there have newer
      sidecars here" for every sidecar-only item, also when the
      archive's edit is the newer one coming home, or a join
      (`panel/archive.rs`, `sidecars_only`)
- [ ] A window test that finds a control by its label or its place can
      pass for the wrong reason: the panel builds only the sections in
      view, so what it finds depends on the window's height. One failed
      on CI alone at the 0.12.0 cut; the rest want an audit, and ids
      (2026-11-17)
- [ ] A slow GPU, integrated or a 2 GB card, runs the learned models at
      a minute or more a frame and stalls the desktop, at any tile
      (§431): time the first tiles and finish on the CPU below a floor
      (issue 181, discussion 168, issue 341). `GREYCARD_MODELS_CPU`
      keeps the learned models on the CPU meanwhile, for a tester's
      timing
- [ ] On unified memory the models' guards see no free figure and let
      every model run; count a capped share (issue 181)
- [ ] No frame is drawn while minimized (issue 195): tried on X11
      only; waits on a Windows run, on an AMD card if one is at hand,
      with `wgpu_core=debug` showing no `configuring surface` lines.
      A Mac's display-link frames pass the guard by
- [ ] On Windows the models' memory guard reads Vulkan's budget while
      the models run on D3D12 (§431); read DXGI's (issue 195)
- [ ] A fill on unified memory at 102 MP on 24 GB swaps: the fill's
      mode is chosen from installed RAM alone, nothing is given back
      after it, and ONNX Runtime's WebGPU provider keeps a released
      session's buffers while another session lives, so sessions must
      go together. Choose the mode from the free figure (issue 181),
      one session at a time with a tiled decoder when short
- [ ] After a fill about 2.5 GB more stays on the card and 0.5 GB in
      RAM at 102 MP, likely the retouched picture as a second
      full-size copy with its upload; hold one where possible
- [ ] The settle's last long frames on a slow GPU (§753): the
      threshold search, the delta's read-back, the stages after the
      sharpen, and making the working set, each one submission still;
      and the shown picture held through a settle after the window let
      it go (about 0.8 GB at 102 MP)
- [ ] The background readers' memory measured on a Mac (§800): the
      log's buffer line beside the footprint, on 100 MP raws
- [ ] A preset or a sync reading a whole raw on the window's thread
      for its mosaic (§800)
- [ ] A rawler source built from a caller's own map (§800), so a
      sparse read needs no buffer at all; upstream
- [ ] The maker note's lens name upstream to rawler (§798), then our
      reader removed
- [ ] The CA measure on Metal and AMD: which operation parts from the
      reference by a thousandth of a pixel (§797; the lead is the green
      interpolation's weights on a clipped plateau); waits on a
      tester's full log
- [ ] §753 on Metal: the pan after a Detail move at 102 MP, and what
      making the sharpen's planes costs per adjustment there
- [ ] The shelf on the laptop it was sized for (§755): rest and peak
      at 102 MP on 24 GB, measured (stepping grew the swap by under
      0.5 GB there, from 4.6 GB before, 2026-11-26); and whether the
      frame just left should always be kept where the budget comes to
      none
- [ ] The open frame is held twice, the CPU base beside its upload of
      full floats (1.2 GB each at 102 MP). Not dropped: a retouch, the
      learned masks, an export, a step to the next frame, and a lost
      device all read the CPU base, each paying a readback (0.3 to
      0.6 s at 102 MP on an RTX 5070 Ti) or a develop again (§758)
- [ ] Three planes on Metal and D3D12: bit-identical and no slower on
      Vulkan, unrun elsewhere; and the shelf's 53 bytes a pixel is the
      Mac's measured 57 less the four dropped, not a measurement (§758)
- [ ] The learned denoiser's buffers stay on the card for the session
      after one denoise; give them back when idle or hidden
- [ ] A WebGPU out of memory that loses no device is not handled: step
      the tile down and remember it for the card (issue 195)
- [ ] A save rereads the XMP it is about to rewrite whole, with no
      bound (`xmp::stage_dated`); every other read stops at 64 MB
      (§705). Bounding it makes the save of a larger one fail
- [ ] lavapipe is 2.7 to 3.8 levels off the CPU on three of the
      widened parity sweep's 8,000 edits (seeds 2, 17, and 20), all
      under a profile tone curve flat at black and at white; a real
      card is within 1.1 on the same edits; cause not found (§702)
- [ ] The Rotate slider's refit can carry a crop edge across an edge
      arrow's band, and the arrow hops aside and back under the drag;
      a handle's drag holds the arrows still, a slider's does not
- [ ] The gamut stage can raise one channel of a color far outside
      the output space as the color darkens, under Whites or Exposure
      down, by 0.08 to 0.14 of full scale on the grids tried; the
      rail's share grows with headroom. Whites itself raises nothing
      (§759). Making the rail monotone moves every saturated light:
      the owner's call
- [ ] A float raw's NaN or infinite photosite develops as a small
      bright blotch: the normalize passes it and the hot-pixel pass
      does not repair it (§759)
- [ ] A float picture already at the half float's limit and pushed
      past it by a GPU stage could become infinite in the viewport's
      texture, black dots at a sun's edge; reasoned, not reproduced
      (§759)
- [ ] The capture sharpen's early stop sits on a knife edge: the
      device and the CPU can stop a 32x32 block an iteration apart,
      and the block moves by up to 3% (§668). A margin past an
      epsilon, or a stop that is continuous across the crossing
- [ ] The noise estimate reads up to twice a plane's own
      neighbor-difference variance in deep shadows, on a Bayer frame
      as on a monochrome one (§668); waits on a measurement across
      cameras
- [ ] Texture alone differs by 1.9e-4 between the device and the CPU
      on one monochrome file: the CPU's running sums against the
      shader's window sums, most likely (§668)
- [ ] Monochrome sensors supported whole: the color tools out of the
      way on a monochrome file, a greyscale export with a grey
      profile, the DNG's vignette opcodes on one plane;
      a fork's pieces welcome as pull requests (discussion 207)
- [ ] A monochrome frame, untested: the camera match, and HDR,
      panorama, and focus merges (§668)
- [ ] Dehaze alone still collapses the capture sharpen's threshold
      on a noisy frame (ISO 3200, Dehaze +50: to zero). The guide
      could be taken before Dehaze too, at the cost of changing
      Dehaze-only edits (§643); waits on a measurement
- [ ] A look rename still rewrites states, and reaches only the open
      folder's sidecars: looks by id (§724 step 5)
- [ ] A snapshot renamed on one copy returns as two after a join. The
      join by heads: a conflict copy for diverged heads, tombstones
      and the later name winning, and the cap over the joined graph
      (§724 step 7, §734)
- [ ] A delete against a rename loses the rename, and three machines
      joining in turn can undo a rename (§734); waits on the join by
      heads
- [ ] The note of edits not saved is out of sight in the lightbox,
      with every pane hidden, and in the grid while an import's line
      shows; so is the archive's note beside it
- [ ] An export leaves the window's device-kept points on the card
      (the sharpen guide's among them, §643) while its denoiser or
      removal asks for room; on a short card the release could drop
      them too, at the cost of the window's next develop (§646)
- [ ] The GPU aberration tests hold each pass's fit within what the
      reference's own fit moves under one ulp of input, shown on
      NVIDIA and lavapipe; an RX 7700 XT's farthest-tile distance was
      never printed (discussion 89). `check()` still holds the largest
      shifts to a flat 1e-4, and the ignored real-frames test keeps
      its flat share
- [ ] A sidecar written again drops what the build does not know: no
      map keeps unknown keys, a value `meta::loose` cannot read is
      written back as its default, and only the edit's version gates
      an older build, so two versions on one synced folder strip each
      other's sidecar-level fields. A minimum-reader field on the
      sidecar and an extra map written back (review, 2026-11-11); a
      fix is built and held on a branch, and with it the note on which
      versions refuse which
- [ ] The join knows a reconciled state by its English label
      (`RECONCILED`, matched by prefix and hashed into the state's
      id), so a reworded or translated label changes the merge across
      machines; the Lightroom import reads the label too, and history
      rows stay English in a translated window. A step's kind as a
      field instead (review, 2026-11-11)
- [ ] The frame's limit of 200 megapixels, what is left: the detail
      bands frame at the same size, so an export just under it peaks
      near 10 GB (review, 2026-11-20)
- [ ] A frame whose export failed leaves the queue (§213) with its
      reason only in the status line, when it is the one failure, and
      in the log; nowhere to read why afterwards
- [ ] `greycard.exe` beside the editor on Windows: double-clicked,
      or run from Win+R, the command line is a console that opens and
      closes. A name or a place that keeps it out of the way (§684)
- [ ] A zip install over a setup install on Windows leaves the
      setup's entry in Installed apps after the zip's uninstall (§684)
- [ ] An edit's pictures made from bytes since written over can be
      kept: a save that changes a file only past its hashed 64 KB head
      at the same length, landing while a keeping or a reduced develop
      of the old bytes runs, leaves the old picture in the grid and
      the strip until the edit changes. A "let go" count per path,
      raised under the cache's lock and checked at the store, every
      stat outside it (§635)
- [ ] A picture past the card's textures, the rest (§683): unverified
      on Metal itself; its 1:1 is the reduced picture magnified, where
      tiles would show the real pixels; a card that takes 32768 still
      exports one on the CPU (`WANTED_TEXTURE_DIMENSION` is 16384);
      the learned models' own GPU side is unaudited for the limit
- [ ] The local contrast's GPU sweep fails one case in a thousand:
      seed 1, case 758, a 55x2547 Steps scene with texture -0.82,
      clarity -1, and structure 1, the GPU 1.3e-4 and the CPU 2.3e-4
      from the f64 port over the 5e-5 limit, on NVIDIA and lavapipe
      alike, on master before §553. The CPU reference is the one off;
      find the term that drifts on a tall thin scene
- [ ] The remove's UNet at a frame's first fill in the editor after a
      restart: 27 s and 40 s on the M5 before §482, whose bench loads
      them in 1.5 to 2.6 s from a warm cache. The window says
      "preparing..." while it loads and the load starts when the Fill
      is taken in hand (§490). Time the editor's own first fill, cold,
      before taking this off
- [ ] The window at rest holds a third of a laptop's GPU on Windows,
      in the Library after a frame was opened (an RTX 5060 Laptop at
      2.3x, discussion 51, 2026-10-29); the same path here draws
      nothing at rest at that scale. The log says since 9680ffd4 when
      the window keeps drawing, with what was on. Issue 104's log
      (2026-11-09) decides it: 660 to 1085 frames a minute at rest in
      the editor, every one for a scope readback, nothing busy
- [ ] A Fast fill on a Windows GeForce RTX 3080 Ti takes 11 to 19 s
      for 24 UNet calls against under 3 s here, and once lost the
      device after a 76 s model load, which the watchdog restarted on
      CPU ops (issue 54, 2026-10-29); the slow path is still to find.
      The 512 UNet is held across a queue since §569 and §578, by the
      card's memory; the branch card-memory's tiers (20 GB decoder
      whole, 24 GB all three) are not taken up
- [ ] A worker develop beside a running merge shares ONNX Runtime's one
      WebGPU context with the merge's own denoiser, which has no lock of
      its own (§578); a merge's models on the worker's holders, or a
      hold on develops while a merge runs
- [ ] Mesa 26.0.8's lavapipe on Ubuntu 26.04 kills greycard-gpu's
      lens test binary with SIGSEGV after its first test (CI,
      2026-11-07); 26.2.6 here passes. CI runs on ubuntu-24.04 until
      the crash is found, as the release already does
- [ ] System and File display profiles differ with the same profile
      picked (issue 53): waits on the reporter's profile; a table-based
      monitor profile is the lead
- [ ] "Finding people" ran forever and the masks broke after, on
      Windows (issue 44): waits on the reporter's log
- [ ] Grain rebuilt to be the best there is (the owner, 2026-11-29,
      who saw light and dark dots, not crystals, at a high Amount and
      Size). Measured against flat-field scans of four stocks: ours
      is a sparse field of round signed bumps, a few to a cell,
      added to the encoded value: excess kurtosis 1.8 to 5.8 where
      film's is 0.1 to 0.6, channels correlated at 0.93 to 0.99
      where film's are at 0.17 to 0.64, a tone weight that floors at
      55% where film falls to 20 to 40%, and, apart from the look,
      point-sampled below 1:1, so at 25% it keeps 2.8 times the
      strength averaging gives and turns to pixel noise. No editor
      has it right at every scale: darktable's and RawTherapee's are
      one simplex noise through a paper curve, Spektrafilm has the
      variance law and no texture. The design: a multi-scale
      Gaussian field with a closed-form pixel-footprint filter,
      through a mean-preserving level cut in a virtual negative's
      coverage, three partly correlated layers; staged as field and
      footprint, tone, color, controls, then a core shared with
      Spektrafilm. Every edit with grain changes, so a process
      step. Roughness keeps its field and gets a new meaning.
      Wants a step-wedge scan or bracketed grey-card scans for the
      tone curve and the Amount's scale. Report, figures, and
      scripts in the captures of 2026-11-29, grain-research
- [ ] Grain in an export made larger than the frame: check that it is
      drawn at the export's size and not scaled with the picture (a
      pixls tester, 2026-11-22); unverified
- [ ] Slint built without its default features, so its OpenGL
      renderer and glutin leave the binary (discussion 168); check
      `cargo tree -i glutin` first
- [ ] A worker test that fails can take the whole test process down
      with SIGABRT, so the run names no cause: seen twice at
      `a_cached_thumbnail_job_finds_what_the_pool_kept` under load
      (2026-11-22). Its wait is longer now; the abort itself is not
      found
- [ ] A left-click that closes the picture's context menu moves the
      picture toward the click, on Windows at 1:1 (issue 179); the
      right press's release may never reach the viewport. Unverified
      here
- [ ] The start again on a refused device (§781, issue 288) seen on
      the tester's Intel HD 520: real WARP and DX12 were never run.
      And its cost there: a refused start or two at every launch,
      since nothing is remembered; a memory that cannot strand a
      healthy machine is the open design. A rung that kills the
      process outright still shows no window
- [ ] On a Mac, the first click in the export sheet opened from the
      picture's menu goes to the picture and zooms it (issue 281);
      the panel's Export button is right. Perhaps the same lost
      release; wants the Mac
- [ ] A right-click while a menu is open does not close it, on
      Windows (issue 179); unverified here
- [ ] The native context menu on Windows opens away from the pointer
      at an interface scale other than 100%: muda places it by the
      system's scale, not ours, in Slint 1.19 as before (§715, issue
      179); on a Mac at a Scale of 150% the menus opened at the
      pointer (2026-10-31)
- [ ] A fill on a denoised frame still gets a little more grain than
      its surround (1.2x at two blocks on an overcast sky after §574,
      where the window's bins mix sea and rock with the sky): the
      quiet quarter of a mixed bin reads high on a denoised frame.
      The parked mosaic noise cap is under AI masks and fill (§398);
      a fill whose own grain exceeds the surround's (3x with the
      profiled denoise) wants smoothing, not grain. Harness in
      target/captures-2026-10-26/fill-grain
- [ ] A file opened from the Finder opens in the editor: the delegate's
      `application:openURLs:` is written but has not run on a Mac;
      try a double-click, Open With and a Dock drop, at launch and
      while it runs (§148)
- [ ] Highlights cannot make clipped light visibly come back (issue
      132, fifteen rounds, 2026-11-17). A region pull reaching over
      white recovers large areas (a sun's disc, a sky) but the trade
      is structural: a gain read wide keeps texture and halos (5 to 13
      levels; darktable's tone equalizer pays it), a gain that follows
      edges flattens what is inside (16 to 48 of 804 cells under
      0.75). The display shoulder is not the lever either: no curve
      adds more than 1 to 2 levels to recovered content, and headroom
      over white costs the white itself. What is left is
      reconstruction before the curve (the learned trial below), and
      for a user today a luminance mask with Exposure down
- [ ] A kept picture of an angled edit sits up to a quarter pixel off
      the full develop: the reduced develop rounds the frame's size at
      its own scale (`frame_of` in `edited_pictures::make`) where the
      export rounds at full scale, so an odd full size gives a
      different span. Frame the reduced picture over the full frame's
      span. Exports are exact; found on issue 145's review
- [ ] A sheet's close gives the focus back to the control that had
      it, not the window: a field under a second sheet stops taking
      text until clicked. And Escape closes the top sheet first, where
      today the model sheet over another outlives it (§664)
- [ ] A toned monochrome style (sepia, cyanotype) fitted along its
      one toning curve: detected as not monochrome today, so it takes
      the color fit and can leak color where the set has no samples
      (issue 144, §665)
- [ ] Toning under a monochrome look: the tint, grading, and color
      curves run before the look table, so at full Strength a grey
      look erases them; a stage after the table, or the look routed
      through the black and white section (§665)
- [ ] A sidecar's history stored without repeating what did not
      change: each of the 50 steps of each version is a whole edit
      today, so a frame with brush masks and one virtual copy wrote
      28 MB, 1,021 mask shapes of which 39 differ. Each mask once, or
      steps as changes; a format change (pixls, 2026-11-13)
- [ ] A merge of camera-framed frames opens at the sensor's aspect:
      a merged DNG carries no maker note (§681)
- [ ] The camera's frame on an Olympus High Res Shot: unverified for
      lack of a sample, its note taken only where it passes the
      plausibility and decode-area checks (§681; issue 145)
- [ ] The window's size and place are written at a close or a quit
      only, so an editor ended by a signal, a force quit, or a logout
      opens as it was the time before (§623). Low priority

## Next

0.14.0: what testers reported against 0.13 is fixed, and a Mac's
window shows a picture's colors as its export does. Before the cut:

- [ ] HEIC on a Mac: a cut file refused (branch `heic-mac-fix`), run
      on a Mac
- [ ] The fill's memory on a Mac: the give-back before the next
      develop (branch `fill-memory-mac-fix`), run on a Mac
- [ ] The profiled denoise on the GPU (PR 397): its give-way, then
      the real card
- [ ] The outside fixes waiting on review (PRs 402 to 416, 427)
- [ ] A hand run on Windows: DX12 has not drawn §806's shader
      variants
- [ ] One string still owed a sign-off: the learned denoise off
      this graphics card
- [ ] The gates green on the last landing
- [ ] The fuzz lockfile and the version bumped together

In if ready by the cut, else 0.15.0: HEIC by libheif on Linux and
Windows (branch `heif-libheif`; wants a Fuji file), and X-Trans CA
on the GPU (PR 400, with process 7).


### Speed

On a fanless laptop the fit view follows a slider without a wait,
the sharpen included, and the first Subject mask is there in ten
seconds.

- [ ] Black and white on a dim, noisy frame still mottles under a
      weight (§802): a wider mean that stops at edges on every level,
      an à-trous of two or three passes into the held texture, where
      the two-level mean tried bled lips into skin
- [ ] The mixer's Luminance sliders read from the wide mean too
      (§802): built on the issue's branch, halves their mottling on
      skin, moves a color edit by up to 19 levels at fine colored
      detail; the owner's call
- [ ] A wide mean refused for want of memory stays per pixel until
      the next develop lands; ask again when the lend gives memory
      back (§802)
- [ ] The live frame on an Iris Xe (issue 372): slow since 0.13 with
      nothing in the background. §806's variants are in; waits on
      the reporter's drag log line from a 0.14 build. The mask
      part's indexed weights cost most on lavapipe; the gamut op
      little
- [ ] After a slider rests the settle's unsplit parts hold the card
      half a second; on an integrated card the sharpen's planes are
      remade at every develop (§745, §753); and a drag's first move
      can meet a prefetch stage already running, up to 1.8 s on an
      Iris Xe, since a stage gives way only at its end (§801)
- [ ] The prefetch's mount check on a Mac (§707): `getfsstat` is
      untested there; open a folder on a share and one on a local
      disk and read the log's prefetch lines
- [ ] The window still walks the look folder on every open
      (`looks::list()`); hold it as the profile listing is held (§708)
- [ ] The SAM 3 encoder's session takes 46 s to build on WebGPU (the
      provider's shader compile, not cached across sessions); a tester
      with People masks pays it per picture the card is given back
      (issue 92, §611)
- [ ] The GPU dual's last traffic (§606): the mosaic goes up twice
      for the AMaZE dual (183 MiB at 45 MP), and the automatic
      threshold's search reads back the full detail result where the
      GPU's lightness would be a third the bytes, if its cube root
      can be held to the CPU's one-step bound
- [ ] A proxy develop for the fit view, as a placeholder and not a
      mode: 2x2 Bayer quads binned to one RGB pixel, shown only while
      the full develop is pending and replaced by it when it lands, so
      the fit view at rest is still the export (§90, §115). The
      camera's JPEG now stands in for the switch (§134), for about
      7 s at 102 MP and 1 s at 24 MP on an M5 (§479): showing it is a
      judgment on those. §270 builds the reduced develop itself, for
      the edited thumbnails
- [ ] The first open of a frame on a machine with no GPU: the
      demosaic (1.2 s at 45 MP) is most of a fresh base's 1.9 s on
      eight threads (§378, §386); with a GPU it runs there (§591, §606)
- [ ] A Clarity or Dehaze move at 102 MP takes 2.2 s and 2.0 s on an
      M5, nearly all of it the capture sharpen's 20 iterations run
      again after the move (§479, §480). Sharpen at the viewport's
      scale while a slider is held, or only what is on screen
- [ ] The Subject model back on Core ML: explicit zero pads get it
      through the parser, but the Neural Engine's compile ran past
      25 min and the GPU alone is four times slower than WebGPU
      (§477); waits on a compile that finishes in seconds
- [ ] The generative remove on Core ML: on WebGPU over Metal a UNet
      call is 2.5 s on an M5 and 8.7 s on an M1, so Best is 71 s and
      230 s warm, Fast 18 s and 70 s, and the first load 17 s and
      47 s (pixls, 2026-10-28). Waits on the UNet and VAE exported
      for the ML Program compiler at fp16; the Subject Conv's parse
      fix carries over, its Neural Engine compile time may too (§477)
- [ ] The fp16 denoisers on WebGPU, measured 2026-11-01 on an RTX
      5070 Ti with tools/denoise/compare.py (§508): 1.3 times
      quicker (v20 2.9 to 2.1 s, v19 1.1 to 0.8 s), PSNR 57 to 68 dB,
      99.9th percentile 0.015 to 0.03 stops in every band, three
      times Core ML's difference though still invisible; kept at
      fp32 for now, the user's call. CUDA unmeasured, no toolkit on
      the machine
- [ ] The GPU's memory on an 8 GB Mac: the local contrast's planes
      are made per run on unified memory already, and a Clarity move at
      102 MP peaks at 12.1 GB on a 24 GB M5 (§479). Waits on an 8 GB
      Mac at 45 MP
- [ ] An AVX2-and-FMA path for the wavelet chain's taps behind a
      feature check: about as much again on a desktop, nothing on the
      Mac; the first x86 assumption, declined twice (§128, §164)

### AI masks and fill

A sky or a person's face is masked from a menu, and a removed object
is filled from what stood around it.

Decided (§34): ONNX Runtime through `ort`, CPU floor with CUDA, DirectML
or CoreML when found; models downloaded on first use with their
licenses, never bundled; a `greycard-ai` crate that core never sees.

- [ ] A deblur in a mask: estimate the blur and reverse it, for a
      subject a little out of focus, which a sharpen cannot bring back
- [ ] AI masks, after Sky (§175): a learned sky matte for dense canopies and twigs
      against glare, where the color-line matte fails (needs clean
      data we assemble); more hard negatives
      for the gate (sky-blue walls, a lake reflecting sky with none
      above it, a snowfield filling the frame); the fog's own plateaus
      where the labels are the sky's outline, and full-size noise
      wherever no floor applies (§345; the seeds and the clip still
      read the diluted map, seeding from the kept one made the
      outline worse); the sky's outline at the frame's top
      edge (a block of blue above a tree left to Foliage); the bimodal
      WebGPU prior
- [ ] Landscape masks, after the first four (§335): Mountain cut by
      the found sky at a ridge as Foliage is (the sum dips to half over
      ten raster pixels at a peak); Grass and Rock next, each a group
      the schema already names, after their hard negatives (a wheat
      field, bokeh, a rockface's plants, a concrete ledge), Ground and
      Road after; Cloud, Cliff, Hedge and a field crop by SAM 3 phrase
      (§252), which the labels cannot name; a cap of one group's matte
      by its neighbors' labels; spires the labels' step under-covers;
      more hard negatives for every bar (fog, snowfields, beaches,
      interiors with plants)
- [ ] The CPU-only ONNX Runtime (§358) run on a processor without
      AVX2, under QEMU user mode with a pre-AVX processor model or on
      a real machine from before 2013; built and reviewed on an AVX2
      machine only (issue #23)
- [ ] MediaPipe's iris landmarks as the CPU fallback for the Iris
      part, where the crop cascade takes about 15 s (§252)
- [ ] Describe your own mask: a free-text field beside the presets,
      fetching SAM 3's text encoder on first use (1.4 GB at fp32, its
      fp16 untried), the phrase and its vector kept in the sidecar,
      and "not found" under the cut (§252: phrases for things absent
      topped out at 0.31). After the parts
- [ ] People: several parts asked at once. The menu's parts as
      checks with one button to make them, the person picked once,
      each part still its own shape in the one mask so it can be
      switched off or removed after; today each part is a trip
      through the menu and, on a group, another click on the person
- [ ] People: Hair and the other whole-route parts with an edge as fine
      as Whole person's (§279): Subject's matte cut by the part's
      neighbors (face, skin, top) as the kept cells, or a matte of the
      hair alone
- [ ] People: the solid fill Whole person has, for Top, Hair and the
      other whole-picture parts (§263)
- [ ] A People mask's person found across outfits and days by face,
      from the people confirmed in a shoot (issue 351's third step);
      the embedding in the index, never a sidecar (§253)
- [ ] The fill's level match past §447 and §448: the picture's own
      texture read past the window's 32 px margin so a pattern with a
      30 to 45 px period cannot move a correct fill; a contact shadow
      wider than the 8 px gap, which leaks; the middle's quadratic
      fitted with one octant left out and shrunk by that octant's
      error, so a sun's glow deep in a wide hole cannot move the fill
      2 percent at a spot; a shadow wider than the carry and shallower
      than the fit, still lifted 1 percent
- [ ] The fill's grain estimate capped by the develop's mosaic noise
      model, built on the branch fill-grain-cap and parked (§398): it
      bound on no frame tried, and its flat tile reads silent on a
      clean bright frame. Waits on a fallback to no cap on a silent
      tile, the DCP map modeled, the learned denoiser's leftover
      measured across ISOs, and a frame where it binds
- [ ] A removal harness: 20 to 30 cases through Lightroom's Generative
      Remove and through us, blind pairs, scored (§380)
- [ ] A fill carried across a white balance change by the working
      space's 3x3 map where the stages between commute with it, the
      regrain drawn again; short of that, the mapped fill as the
      stand-in a pending patch shows while its fill is made again
      (§569)
- [ ] A very small TIFF loses its color profile: the decoder refuses
      a profile tag larger than the picture's own bytes; read it from
      the TIFF's directory ourselves
- [ ] The collections sidebar with thousands of collections: one row
      a collection, 0.4 s a settle at 5,000 (§738)
- [ ] A fill kept across a change under it, a lens correction among
      them, so twenty fills are not made again for one slider; what to
      show where a kept fill no longer matches (discussion 59,
      2026-11-24)
- [ ] A fill's regrain where the ring around the hole is full of
      detail: a ridge against sky got heavy, blotchy grain in the
      filled sky at 1024 and at 512, the noise estimate reading the
      ring's detail as noise (2026-11-21)
- [ ] An existing fill's model changed in place (LaMa to Fast or
      Best), keeping its path, so a hard outline is not drawn again
- [ ] A thumbnail's and a strip picture's AI mask made again under
      the frame's fills, as the viewport's is: where a fill covers
      part of the shape the two can differ
- [ ] An AI mask made again under fills goes stale when a fill is
      remade at another size (512 against 1024), or when a fill that
      does not overlap the shape changes the picture it was found on
- [ ] A fill in hand stopped between UNet calls when a develop is
      asked for, up to 36 s saved at 1024 (§569)
- [ ] The Fast fill's files uploaded to greycard-rorem-fast (the
      registry already names them, §429), then its time on an M5,
      where Best is 70 s a fill; and whether a choice made on a
      selected patch should also set the default for the next
- [ ] A removal harness run with Fast beside Best, and a longer
      low-rate tail or a hole-mean term in the distillation's loss if
      the shards on large holes are worth chasing (§429)

### Color

A camera's own profile and look are a picker away, and a chart shot
makes a new one. This and the library can swap order on what testers
ask for first.

- [ ] A Fujifilm DR frame's lift, what §775 left: the masks' models
      see the frame unlifted; a merge's output and the command line's
      linear DNG do not carry it; the camera match develops without
      it, and its pairs at these settings register poorly (discussion
      247); Reset to Original reads the RAF's head at each history
      refresh for a frame whose history was trimmed; D-Range Priority
      and the other makers' modes wait on a file that says by how
      much
- [ ] The DR lift measured on real frames (2026-11-30): 18 DR400
      frames of a GFX 100S II sit 0.06 stops under their camera JPEGs
      (sd 0.07), flat from shadow to highlight, and the camera's own
      lift reads 2.0 stops, so the lift stands. Left: DR400 highlights
      keep their detail but at about 0.8 of the JPEG's local contrast,
      a steeper top shoulder to try; and that body at ISO 80 to 100
      (where it writes black 64, not 1024) opens 0.4 stops over its
      JPEG, cause unknown. No DR200 frame was measured
- [ ] The rest of a phone's DNG (§474, §513, §808): `WarpFisheye`
      and `FixVignetteRadial`. A 48 MP ProRAW and a JPEG XL one are
      unseen: rawler decodes JPEG XL tiles, and asserts where a
      stream's size and its tile disagree
- [ ] Depth's fill pixels laid in without the file's gain map, as
      the depth picture is made (§808)
- [ ] A DNG's forward matrix dropped when it contradicts its color
      matrix and the file has no profile tables, in place of naming
      CHDK (issue 201); waits on Adobe-converted DNGs to calibrate
      the distance, since a profile's pair sits 14 to 20 ΔE apart
- [ ] A DNG's warp on the GPU (§513): 0.4 s a develop at four threads
      on the CPU today, once per base
- [ ] A margin past the default crop demosaiced for a DNG's warp
      (§513): the warp reads the crop alone, so where its source falls
      outside (about 2 px at a Pixel wide's corners) the edge repeats
      as a faint smear; Adobe reads the active area's border

- [ ] Color accuracy against a chart: a 48-patch chart shot per camera in
      daylight and under tungsten, kept with the samples, and an ignored
      test that develops each at the default edit and prints the mean and
      worst ΔE per patch, the greys' neutrality and the skin row; the
      first absolute color number, before any matrix work. Waits on the
      chart arriving (ordered 2026-10-13)
- [ ] AgX made the default display curve, after the camera match below
      is refitted under it and §141's baseline and §143's medians are
      re-measured under it: sidecars written before the flip read as
      per channel (a schema rule, so no edited picture moves), a
      picture with no sidecar gets AgX; the viewport timed on an
      integrated GPU and lavapipe first (§231). The match under AgX is
      10 to 20 percent worse than under per channel on the same frames,
      all of it per-frame lightness, and better than today's per channel
      once the exposure match converges (§238), which it does since §240.
      Waits on a refit of the library under it
- [ ] A per-frame contrast term in the camera match's fit, measured
      first with `--match-compare`: the offset and slope oracle puts the
      held-out ceiling at 0.0131 per channel and 0.0146 under AgX (§238)
- [ ] The camera match's black cut on the camera's side only, or scaled
      to the curve, so a table fitted under AgX sees the toe it crushes:
      a quarter of the deep-shadow blocks per channel keeps are lost
      under AgX (§238)
- [ ] The comparison tool's baseline from one pipeline: render per
      channel from the same linear develop the OpenColorIO renders
      start from, so a difference is the transform's and not the
      export's lens profile, crop or look (§227, §230)
- [ ] The scene-referred tail's remaining parts (§226; the gamut op
      landed as §735): (2) the master point curve on a norm with the
      channels scaled by one ratio, the R, G and B curves per channel;
      (4) the clamp into the curves' range dropped once the curve's
      range is guaranteed. Each behind the comparison over the archive
      sets and its own notes section
- [ ] The gamut op's cost: 3.3 to 3.9 times the clamp's finish on
      saturated frames (§735)
- [ ] The gamut op's hue drift to a reach of 1.2 (1.07 degrees sRGB,
      1.16 P3, against 0.1) and the neon pink's sRGB-to-P3 hue (1.60
      against 0.5), held to what was measured (§735)
- [ ] Blue stage lights' hue reversals under the gamut op, a little
      over the clamp's on four frames (§735); measure again on more
      sets
- [ ] The camera match's developer runners' constants
      (`fit_lightroom`, `measure_baseline`), fitted under the clamp,
      refit under the gamut op (§735)
- [ ] The guide's lines on Per channel's hue shift toward white, and
      on the clipping lamp's black end, checked by eye under the gamut
      op (§735)
- [ ] The demosaic's direction choices flip on inputs a millionth
      apart (AMaZE, RCD and VNG4 alike), so a frame's GPU and CPU
      chromatic aberration outputs, equal to 1e-5, still export a few
      single pixels dozens of levels apart, which the capture sharpen
      doubles; decide whether a tie-break makes them stable (§264)
- [ ] The color curves' lightness axis near black: the shift is looked
      up by Oklab lightness, a cube root whose slope is unbounded at
      zero, so a few parts in a billion of light at a clipped channel
      read as a lightness near 1e-3 and a curve with a point under 0.05
      turns them into a cast of whole levels; the random parity test
      draws its points from 0.05 for that reason. Decide the axis's
      floor or shape so the curves are stable at black, and lift the
      draw back to the panel's 0.01. §239's fade at black (a shift reads
      light under 2e-6 as black) may be that floor; try the 0.01 draw
      over the seed sweep
- [ ] A fuzz target for the camera style reader, every maker's (§656)
- [ ] Camera match follow-ups (§181): the error held out over every
      frame (§240) deciding whether a new fit of the same body from
      another folder replaces the table there, where today more frames
      wins; the per-lens radial report fed into the vignetting line
      under Upstream; Sony's Picture Profiles and Panasonic's newer
      Photo Styles (§265)
- [ ] Camera match Refine: the frame on screen, or the selection,
      pinned into a group's sample and the group fitted again, with the
      pinned frames' error and the rest's said before and after; a
      pinned frame that will not register, or has an adaptive setting
      on, refused with the reason. Fast because each frame's block
      pairs are cached under the cache directory, keyed by the frame's
      content hash and a version of the default develop, so a fit over
      a group develops only the frames it has not seen; the held-out
      error over every frame (above) reads the same cache with one
      frame left out each time, and its per-frame list is what says
      which frames to refine with. Never a nudge of the table toward
      one frame: a refined table is still one fit over a sample, so
      the replacement rule still counts frames
- [ ] Profile making from a chart shot, after dcamprof (§78)
- [ ] A DCP's look table read after the edit's Exposure, as DNG has
      it: a 3D table in the viewport's shader and the export's finish,
      under the masks' local exposure. Today it is read where the
      default develop would be, so an edit 2 EV up reads it 6.8° of
      hue off on saturated colors (§639)
- [ ] A switch on the Camera section for a DCP's look table, so an
      old edit can take it without choosing another profile and back;
      new words (§639)
- [ ] A DNG's own embedded hue map and look table on the embedded
      route, which reads the matrices only (§639); a Pixel 9's own
      render stays 9 to 13 ΔE00 from its preview without it (§808).
      With it, a DNG's tone curve offered where the file has no gain
      table, and a GainMap in OpcodeList3 applied after the demosaic:
      Adobe-converted drone DNGs open flat and green without the
      three (issue 422)
- [ ] An Adobe lens profile's off-center optic and its green-channel
      and tangential chromatic terms, unmapped in §497 (a center field
      in core's LensCorrection first)
- [ ] RawTherapee's DCP profiles offered for a fetch: they are made by
      that project under the GPL, so they can be hosted by us as the
      Sky model is and fetched into the profile directory from the
      Camera section for the bodies they cover, a one-click profile on
      Linux before the chart shot exists (§78); with attribution and
      their license shown as lensfun's is. Waits on a tester asking,
      since it covers a fraction of bodies and the chart shot is the
      real answer
- [ ] The monitor's own profile on Windows: read it from WCS, so
      "System" means the display rather than sRGB, as colord does on
      Linux and ColorSync on a Mac (§428). Today the viewport falls
      back to sRGB there unless an ICC file is picked by hand, which a
      wide-gamut monitor makes wrong (§137)
- [ ] The default's saturation and the reds' skew, measured under AgX
      once it is the default (§230): the per-channel curve's slope
      added chroma in the mid-tones that read as over-saturated beside
      ACES 2.0 and AgX Punchy (§227), and its yellow skew of bright reds
      is what the eye expects where AgX holds them and they go pink.
      Measure the default develop's chroma by lightness band against
      the camera JPEG and a Lightroom export on the reference set, and
      the reds' hue the same way; Punchy's saturation and the camera
      match's fitted table are the two places to put the answer, not a
      skew of our own. Waits on AgX as the default
- [ ] AgX's contrast and white as the feel track's controls (§231): the
      port ships Blender's slope over a range shortened to put white at
      the sensor's clip, about 19 percent more contrast per stop than
      Blender; a second construction keeps Blender's contrast per stop
      (`GREYCARD_AGX_SOFT`, no user control), and the user could not
      pick between them on 33 frames. Decide whether contrast, white
      and the inset's rotation (the reds' warmth, the lanterns) are
      sliders, a preset's, or fixed, by the track's rule. A Mac tester
      (2026-10-20) asks for the slope, the toe, the shoulder, the
      contrast, and the width exposed by hand; a pixls tester
      (2026-10-22) for the pivot and the toe and shoulder powers, as
      darktable's sigmoid has them
- [ ] OpenDRT (jedypod's open display transform) evaluated beside AgX
      as a second display transform, with its parameters, on the
      reference set; asked by the same tester
- [ ] Reference frames for the feel: eight frames with a Lightroom edit
      each and the greycard values that match, a check of the default
      develop's brightness against the embedded JPEG, a slider response
      weighted to the first third of the travel, an Auto from the
      histogram (§85). Seven frames in and measured (§143); the
      baseline landed from them (§141). Still wanted: Lightroom bases
      for the forest, the torii, the pagoda and the flowers. Start from
      §150: the set, `tools/reference/`, where each control stands and
      what is open
- [ ] The baseline per body, after §348: the anchor is the user's call
      (the Canons pooled by session gives the GFX 100S II 0.52, equal
      weights 0.59, the R6 Mark II alone leaves it at 0.8, the camera
      JPEG itself takes every body down a quarter to half a stop:
      R5 0.76, R5 Mark II 0.54, R6 0.51, R6 Mark II 0.33, GFX 0.22,
      Z 6 III 0.66); the R6 Mark III and Z 6 III sit past the line by
      frame and want more sessions, the Z 6 III its High Efficiency
      raws; the two anchors read 0.21 apart by session, which §143
      also says, and whether the R6 Mark II's 0.8 is right is
      Lightroom's to say from history pairs of that body; Adobe's
      `BaselineExposure` from a DNG per body as the second yardstick;
      the fitted looks' own brightness (the GFX's 0.16 most); the
      import's offset on unedited frames (now 0.62 stops apart, §342)
- [ ] Whites and shadows reshaped against the set: whites moves only
      the top where Lightroom's moves the mid-tones, and wants two more
      frames of whites exports; shadows over-lifts the mid-tones of a
      low-key frame; the tops still sit 0.1 to 0.2 stops under
      Lightroom's where they are not the sensor's clip (§143, §145,
      §149, §150). The range decision is made (§315); wants the Lightroom
      whites exports
- [ ] The guided plane's halo at a hard edge, measured; darktable's
      exposure-independent guided filter if it shows (§85)
- [ ] The contrast filters weighted by chroma through the whole range,
      so a filtered sky keeps its gradient instead of going down as one
      flat band (§87). A change to the default look; waits on the
      reference frames
- [ ] The black and white base grey: Oklab lightness, where every other
      editor mixes the channels, so None starts flatter across hues than
      people expect (§87). A change to the default look and to every
      mono edit written; waits on the reference frames

### The library

Directories stay the truth; the catalog is a rebuildable index (§72).
A moved shoot is found, not flagged missing, and a Lightroom catalog
comes across with its ratings and collections.

- [ ] An edit made on another computer arrives when its frame or
      folder is opened: today the archive's copy is compared only
      before our own write to it, or at Back up and Bring back (§244)
- [ ] `.ori` offered to greycard by the system: the Linux desktop
      entry and the Mac's Info.plist do not name it (shared-mime-info
      has no type, Apple's `com.olympus.raw-image` is `.orf`), so it
      wants types of our own. And an import pattern with `{seq}`
      numbers an ORF and its ORI apart (§671)
- [ ] The filter bar's last two chips: a "none" chip for frames with
      no value for a facet (decide it with a library of phone JPEGs in
      hand), and an error row in the index for a file whose hash fails
      so it stops showing under every chip (§168). The all-roots view
      and the filter remembered between sessions are there since §174
- [ ] The filter's ranges, what is left (§695): Home, End, Page Up,
      and Page Down with a handle focused change the frame; both
      handles say one label to a screen reader
- [ ] Left for a screen reader: menu items have names but no role
      (Slint has no menu-item role: upstream); pane edges as sliders
      need a name each ("Left panel width", and so on, the owner's
      words) and their size as a value; crop handles and the curve
      need focus, arrow keys, and a value read out; a chip cannot be
      held out by a screen reader's press
- [ ] Several values of one number field in the filter text,
      `focal:35,85` or `iso:400,800,1600`, for the picks a range
      cannot make (two primes, full stops only); how a range shows
      while a list is typed; and maybe a way to pick them in the
      panel, the range switched to chips or a box that turns typed
      values into tags
- [ ] A frame renamed on one side of a backup pair keeps its old name
      in the destination's stack copy (§511): a stack's revision
      without file names, or Back up renaming the destination's file;
      the user's call
- [ ] A file browser of our own for Back up and Bring back, to pick
      the folder on the other side and see what is there, and for the
      other places a folder or a file is chosen
- [ ] The Lightroom mapper, after §342: the scales the fit proposes and
      did not ship (highlights, blacks, the curve, the mixer's bands)
      wait on a second shoot with export history; six exports from
      the catalog of about 280 (the user's, on Windows): a virtual
      copy of one GFX frame and one R5 Mark II frame with every
      develop setting reset, then each with Shadows +50 alone, then
      Highlights -50 alone, into the shoot's export folder so the
      history pairs them, to tell the profile curve's shadow lift
      from the sliders' reach (both bodies sit a stop under Lightroom
      below L 0.3); the mixer's green band against Lightroom's; Adobe's
      `BaselineExposure` from a DNG per body as the generalization
      check; whether an unedited frame of a body takes its offset on
      import (today only edited frames do, so neighbors land 0.9
      stops apart); the refitted Provia, Reala Ace and R5 Mark II
      tables proposed by the fit darken against the no-look render,
      a question for the camera match before they are installed;
      the grading wheels' scale, shipped at two thirds by eye
      (§365), from exports with only the highlights or the shadows
      wheel set, and the lightness curve against Lightroom's
      Blending and per-wheel Luminance, which the mapper does not
      read
- [ ] Re-map frames untouched since their import: an imported frame's
      history starts at the "Imported from Lightroom" state, so a
      later mapper (a fitted scale, a key newly carried) can be run
      again over every frame whose history holds nothing after it,
      with no edit of the user's moved; the mark the import leaves is
      what makes it possible, so it stays reliable
- [ ] darktable's XMP history imported as RawTherapee's profiles are
      (§328, §340), if a tester asks
- [ ] The RawTherapee sheet: a menu entry back into it for a folder
      already answered, and its frame list laid out lazily rather than
      capped at 200 (§340)
- [ ] A capture zone from a maker note, what is left (issue 326): a
      Canon's TimeInfo (0x0035), whose TimeZone seemed to hold the
      daylight hour already on one R6 II file, so it waits on more
      files; a Nikon JPEG or HEIF, which takes another path; and a
      file with OffsetTimeDigitized alone, whose Original should be
      that and not World Time. A shifted capture time keeps the
      zone, as below
- [ ] A time zone shift beside the capture time shift: a "Time zone"
      choice in the sheet that moves the local time and the EXIF
      offset (OffsetTimeOriginal, OffsetTimeDigitized, the XMP date's
      zone) together, so the moment stays the same and a camera left
      on home time reads local; the plain shift keeps the offset as
      the camera wrote it, right for clock drift and wrong by the
      shift for a zone, which readers that combine the two will show
      (decided 2026-10-18, kept simple for 0.8.0)
- [ ] Lightroom's healed and removed spots brought across: the
      catalog's `RetouchAreas` (heal, clone, and the Remove tool's
      spots) as our Heal, Clone, and Fill repairs at the same places,
      so a frame cleaned up there is not dirty again here; a Remove
      spot needs a Generate, so it comes across as strokes or is made
      on first open. Until then the import report could count the
      frames whose spots stayed behind
- [ ] Lightroom catalog import follow-ups (§337): a catalog row for a
      camera's JPEG beside its raw mapped onto the raw's frame (wants a
      catalog made with JPEGs as separate photos; none held has one); a
      Flip carried, not counted (the Upright transforms are, §789); a camera
      rule passing some cameras carried once the filter has a union of
      terms; a root guessed from a folder holding part of a shoot
- [ ] A map: the frames' EXIF GPS on tiles, a click to select them, a
      position given to a frame by hand, and a position copied from a
      frame that has one to frames that do not. Low priority; asked
      again 2026-10-19 (issue 30)
- [ ] The survey's ends for NEF, ARW, RW2 and DNG (§324): the IFD
      chain, EXIF and maker note walked to where they end and read as
      the head, the DNG's directory at its end as the tail, so those
      bodies read kilobytes over a share where today they read whole;
      a size cut through a TIFF is never safe, since a zeroed gap can
      make rawler ask for gigabytes, which aborts and no guard catches

### Culling and search

A card's worth of frames comes back in a first-pass order: bursts
grouped with the sharpest on top, missed focus and closed eyes said,
and a picture found across the library by a phrase or by a person.
A model suggests; a flag, a rating or a keyword is only ever set by
the user.

- [ ] The capture date in the Cull panel: a date range beside the
      other filters, and the camera's own copyright and artist
      shown read-only in METADATA (discussion 147, 2026-11-14);
      `date:` in the search field is the only date filter today
- [ ] The camera's focus point, the rest (§688, §692): Nikon DSLRs'
      viewfinder points, which need each body's grid; Sony compacts,
      Pentax, and NRW; older Canons' AFInfo and Canon DNGs; Fujifilm's
      exact middle, refused unless a face holds it; the point through
      the lens correction; in-camera aspect and crop modes, refused
      today; among several
      areas in focus the nearest the frame's middle is taken, where a
      face or the largest cluster would be better; culling can show
      the point, and the focus score can be taken there
- [ ] The focus score taken on the subject where the Subject mask
      finds one, on the frame otherwise (§559); the command line's
      passes scoring too
- [ ] Closed eyes said from the face parts the Parts mask already
      finds (§252), as a term and a mark on the tile, never a reject
- [ ] Pick the best of a burst by pairs: two frames of a stack or a
      selection side by side, the better kept and the next brought in
      against it, until one is left; the winner flagged or rated, the
      rest untouched unless asked
- [ ] A justified layout, each row's pictures scaled to fill the
      width, tried in the lightbox first: it shows a chosen few to
      compare, has no folder tiles and no column for the arrow keys to
      keep, and wastes the most on a portrait among landscapes. The
      grid keeps its fixed cells for the reasons §417 gives until the
      lightbox says whether it is worth their cost (issue 243)
- [ ] From the lightbox straight to Develop on one of its frames, and
      back to the same lightbox: an outlier seen there adjusted and
      compared again
- [ ] Focus peaking in the lightbox: its tiles are Slint images, not
      the viewport's draw, so Shift+J does not reach them (§542)
- [ ] Search by phrase: an image embedding from a CLIP-style model
      (SigLIP 2 a candidate, its license and training data checked)
      computed by the indexer from each preview and kept in the
      library index, never a sidecar; a phrase in the filter field
      ranked against them
- [ ] Suggested keywords from the same embeddings, kept apart from the
      user's own until accepted into the meta section
- [ ] People across a shoot (issue 351, a contributor's design and
      prototype): faces and figures grouped, a review view (cards,
      suggested duplicates, merge, split, "different", a name), a
      confirmed name written as a keyword so other tools see it, a
      Person facet and a `person:` term, and coverage: who has no
      frame at or above N stars. A model suggests and nothing is
      written until the user confirms. Face embeddings may be kept in
      the library index and nowhere else, never a sidecar or XMP
      (§253): off until turned on for a library, with a Forget faces
      that deletes them. Merges, splits, and "different" marks are a
      file a shoot beside the collections, keyed by content hash and
      box, holding no embedding. First the review view and the
      decisions on figures and the color signature, with AuraFace's
      recognizer and SFace measured beside it, not after. The indexer
      pass and the figure crops' embedding are shared with Search by
      phrase
- [ ] A status line and a cancel while Stack bursts reads a big
      root's previews, a minute a card and longer for Fuji

### Merge

A bracket, a focus stack, or a panorama becomes a linear DNG beside
its sources, through one pipeline (§523): each frame to camera RGB,
registered onto a reference, put on one scale, merged by weights,
written as a float DNG with its headroom and a noise profile. The
brackets and the panorama to shoot for testing are in
`docs/test-frames.md`.

- [ ] Next: the re-merge's rename over an open file tried on Windows
      with §558's retry in `promote` (§541, §543)
- [ ] A focus stack's spill where one or two channels clip, and on
      X-Trans: the hold wants all three at once, about a fifth of a
      blown area, and fires on no X-Trans frame; tell the clip a
      channel at a time (§747)
- [ ] A focus stack's glow round a bright unclipped object, and the
      black middle of a dark object on a bright ground: the wider
      hold harmed crossing hairs and was taken out; its patch and
      scenes are kept (§747)
- [ ] A focus stack's highlights tried on real frames at one
      exposure with a blown area (§743)
- [ ] Clarity on a merge with headroom: its shadow fade reads the
      file's levels and starts early (weight 0.62 against 1.0 five
      stops under grey at 1.55 stops); decide where the highlight
      fade sits with it (§741)
- [ ] Dehaze on a merge with headroom: the guide's epsilon is off by
      the headroom squared (69 times on a 3 stop HDR merge), so the
      transmission is softer and halos wider (§741)
- [ ] A luminance range mask on a merge with headroom: lightness
      reads under the reference frame's, 0.49 of it at 3 stops (§741)
- [ ] A focus stack of X-Trans frames tested: the synthetic DNG
      writer writes Bayer only (§739)
- [ ] The focus stack's available-memory readers run on a Mac and on
      Windows: compile-checked only (§709)
- [ ] A focus stack's faint texture tried on a real stack of eight
      frames or more, and its time measured in a release build: the
      bed is the only evidence (§740)
- [ ] A noisy focus stack's faint texture: little is gained at four
      times the noise, and nothing in deep shadows (§740)
- [ ] A focus stack's placing tried on real frames at one exposure:
      a tripod, fifteen frames or more, a flat textured target at an
      angle, shot both ways (§746; issue 134)
- [ ] A focus stack shot on a rail placed by a shift alone: with a
      fixed objective and the camera moved, every plane is taken at
      one magnification, so the scale we fit for a breathing lens has
      nothing to find and can only mislead on frames that are mostly
      blur. Told from the frames or chosen; waits on a tester's
      reference stack of 400 to 500 frames with Helicon's results
      (email, 2026-11-29)
- [ ] A focus stack of two to five frames, or of coarse steps, placed
      blind to blur: the guard turns most of their links away, and a
      stack that is mostly blur stays 10 px out (§746)
- [ ] A focus stack corrected by hand: a region taken from a chosen
      frame, as Canon DPP and Shine Stacker offer (issue 134)
- [ ] Phase 1's leftovers (§525): the CA fit taken from the frame with
      the most voting tiles rather than the reference, measured on a
      real bracket with a clipped sky (§529); the Highlights pull's aim
      at display white measured on a real bracket (§528); a noise model
      with the merge's steps in it for its readers; a faster Deflate in
      rawler, upstream (libflate does 30 MB/s a thread, §536); the
      per-frame learned denoiser offered in the action and the command
      line; the measurement on a real tripod bracket
- [ ] Phase 2's leftovers (§530): a merge in strips so the 100 MP cap
      can go (a 20-frame handheld set is refused only after its walk;
      two shifted 61 MP frames are refused, issue 417);
      a sphere; the uncropped canvas; the learned denoise on by default
      once the store offers the tier; the lock check against a merge
      started in the same microseconds
- [ ] Phase 3's leftovers (§612): the merge on a real handheld bracket
      and a hand-stepped focus stack once they are shot; the deghost
      ledger's seam where its hard rejection meets the soft one at the
      reference's clip edge; the budget's row boundary on a mover; the
      4σ test against the demosaic's correlated chroma noise
- [ ] A bracket finder: a burst whose EXIF exposures step marked as a
      bracket, so the merge can be asked of a whole card (§523)
- [ ] A bracketed panorama in one step: the selection's frames
      grouped into brackets by their exposure steps, each bracket
      merged, and the results stitched; today each bracket is merged
      by hand first (issue 246)
- [ ] A Compress slider in the Light section: the guide plane of §85
      pulled toward mid grey by a strength, so bright regions come down
      and dark ones up together and the texture inside each rides on
      top untouched (Durand and Dorsey's base and detail, with the
      guided plane as the base; no new pass, the plane is cached
      already); an Auto from the frame's range in stops. One slider,
      not a filmic module with a shoulder and a toe. Wanted most for a
      merged bracket written with headroom; waits on the guided plane's
      halo measurement under Color, since one slider moving the whole
      plane makes any halo count

### The engine

The command line renders an edit exactly as the editor exports it,
through one develop engine below the window. An outside review of
the layering (2026-10-29) found the direction clean and the engine
still inside the window's crate; the big move waits on its design
section, and the small items go first since they shrink what it
touches.

- [ ] The editor's `--export` flag dropped, one release after §514
      made it an alias of `greycard export`
- [ ] The render gate (§733) enforced on macOS and Windows. Waits on
      `render_gate_spread` run on each
- [ ] The render gate's fixtures near the thresholds it misses:
      capture sharpen's spike and flat tests, CA's shift blur, and the
      hot pixel threshold
- [ ] Markesteijn's direction choice ties exactly beside a clipped
      plateau, so an ulp upstream moves pixels at a hard edge against
      clipped light (§733)
- [ ] The choices an edit looks up, recorded in it: the learned
      denoiser's model beside its tier, and the lens matched
- [ ] A generative fill kept as made, and not made again because the
      fill's version moved
- [ ] At 1.0, prior process versions offered: an edit keeps the
      rendering it was made under until its owner updates it
- [ ] An older build writing meta (ratings, flags, keywords) to a
      newer build's sidecar, which needs a top-level catch-all (§734)
- [ ] A newer build's unknown fields carried through an older build's
      edit, or read-only kept (§734)
- [ ] The delta writer: history entries as differences, which this
      build reads and never writes (§734)
- [ ] Another computer's edits fetched from the archive when a frame
      opens, not only at Back up, Bring back, or a save (§734)
- [ ] `history` and `redo` made crate-private, as the other state
      fields are (§734)

---

## Pool

Not yet in a track or in Next. An item joins one when its "waits on"
clears or a tester asks for it.


#### Editor

- [ ] The panels on the other side, or all on one side, for a
      left-handed desk (discussion 192)
- [ ] A screen reader's press while a menu is up: the mask row
      ignores it, as a click only closes the menu; the preset,
      collection, strip, and grid rows have the same guard on a click
      and are unchecked for a press; the press does not close the
      menu (Linux only, where the menu is drawn in the window)
- [ ] The suite in French (`GREYCARD_TEST_LANG=fr`) still fails 386
      tests, none a lookup: 378 assert on English words (status lines,
      notes, labels) and want data compared instead; five measure a
      layout against English word widths
- [ ] In a decimal-comma language a slider's fractional step, minimum,
      and maximum are lost to a screen reader: Slint writes the number
      with the language's separator and reads it back with `str::parse`
      (an upstream issue to file)
- [ ] The develop view's rating badge keeps its spoken label while
      invisible under the grid; a size in French prints "2.5 Mo" with a
      point
- [ ] Words left in English in a translated window, each waiting on
      new strings: the scope tabs (Wave, Parade, Vector); the models'
      descriptions under Settings, Models (greycard-ai's registry);
      the noise model's choices; a new mask's default name. And the
      filter's flag chips share the frame menu's verbs ("Pick",
      "Reject"): a "flag" context of their own
- [ ] A CJK region's typeface for a user whose window is in another
      language (from the system's locale), and in the watermark's
      own font collection (§727)
- [ ] The draft catalogs (de, es, it, ja, ko, pl, pt_BR, zh_CN,
      zh_TW) read by native speakers; each has its glossary and the
      choices most in doubt listed for the reader. Spanish first in
      doubt: "sección" for a section of the develop panel, where a
      reader expected "herramienta" (a tester, 2026-12-02); changed
      across the catalog or not at all
- [ ] Failures as a dialog queue, not a status line: a failed outcome
      today becomes "failed: {message}" in the status bar
      (deliver.rs); a queue of typed errors with a kind, the frame it
      concerns, and a next step (retry, open the log, report), shown
      one at a time and never lost under the next status. A sidecar
      that could not be written gets its own recovery sheet (an
      outside review against CalibRaw, 2026-11-02)
- [ ] The AppImage offering to install its desktop file and icon, as
      the tarball's `install.sh` does: without one GNOME has nothing
      to match the window to, shows no icon, and may group it under
      another program (issue 294)
- [ ] The learned tools on a glibc older than 2.38: the bundled GPU
      runtime's `libwebgpu_dawn.so` needs 2.38 where the CPU-only
      runtime needs 2.27, so Ubuntu 22.04 (2.35) may have no learned
      tools at all. Fall back to the CPU-only runtime where the
      bundled one will not load. Reported on 20.04 (issue 294); not
      tried on 22.04
- [ ] The hardware greycard needs, said plainly on the install page:
      the GPU it wants, and what a machine without one gets (issue
      288)
- [ ] A Flatpak on Flathub: the AppImage's contents under the
      freedesktop runtime, the GPU, the roots and the model cache as
      portals or holes, the ort dylib and the models fetched into the
      sandbox's cache; the one install path Linux testers ask for
      first, and where the other open editors are found (an outside
      review, 2026-11-02)
- [ ] A `with_translation_domain` setter in slint-build, patched on
      the fork and sent upstream, in place of the build script
      renaming the package to pick the catalog (§616)
- [ ] Every section switch and button a bindable action in the keys
      table (§390), so a key applies the lens correction or opens the
      crop; a key that applies a named preset beside it
- [ ] Default folds: a set of sections folded by default; and the
      scopes folded away on a small screen, their space to the panel
      (the sections' order is dragged since §689). Asked by a tester
      beyond it: a section hidden outright, named layouts of sections
      for a kind of work, and the header's metadata and histogram
      folded as a section is
- [ ] Sections switched off in Settings: a list of the Develop
      panel's sections, each shown or hidden, so the panel stays short
      as more are added (a tone equalizer, a color harmonizer). A
      hidden section's values still apply to a frame that has them,
      and the panel says so
- [ ] Compare on the developed picture and on chosen frames: today
      it is the camera JPEG's alone and takes the frames that follow
      the open one; a tester wants the selected frames side by side
      as edited (email)
- [ ] A slideshow of the grid's frames with a plain cross-fade (a
      tester, email)
- [ ] A click that zooms to 1:1 in Cull's loupe and compare, as it
      does in Develop (asked by a tester); in compare a click chooses
      the frame today, so the zoom needs a gesture of its own there
- [ ] Edit in with a set of frames, for an outside focus stacker
      (Helicon Focus, Shine Stacker), and its result back beside them
      as a merge's DNG is (asked by a tester; a small audience)
- [ ] Before and after: the picture against a chosen history step or
      snapshot under a wipe the pointer drags, a history row's context
      action setting the Before and leaving the frame clearing it, as
      Lightroom's Copy History Step Settings to Before; and the last
      render kept when a section is switched off or on, so Denoise's
      toggle shows its difference at once under the wipe instead of
      after the whole chain runs again; two snapshots side by side
      asked for too (pixls, 2026-11-01; issue 107, 2026-11-09; issue
      100, 2026-11-13; issue 339)
- [ ] The curve's backdrop in two corners left by the fix for the
      weighing and the Original: a histogram dispatched under the
      Original can land just after it goes off, and a history row's
      preview replaces the edit's as the Original did
- [ ] The curve's dropper under a mask: the picked tone leaves the
      masks out (`finish::pick`), so where a mask changes exposure or
      its own curves the point lands off the tone picked in the global
      editor
- [ ] Bezier handles on a curve's points, so a point's reach along
      the curve can be set
- [ ] The crop's overlays: the grid's line count and spacing chosen
      so a line can sit near a horizon; the golden spiral's squares
      drawn, and a turn of its own for the spiral and the triangles;
      a color and a weight for the lines, thin and white today and
      hard to see on a bright picture (a tester, 2026-12-02), the
      perspective guide's and the level's with them, thin on a dense
      screen (issue 307)
- [ ] Other overlays filled only as a frame draws, as the guide's
      kept line was (issue 307): a mask's picks and boxes when another
      component row is chosen, and the person boxes when the parts
      chooser is escaped, may show one event late where no develop
      follows. Unconfirmed; fill them at the event if so
- [ ] The perspective guide's two lines kept on the picture with
      ends to drag, the correction following them, until Done: a
      line a little off is nudged, not drawn again (issue 307)
- [ ] The metering mode and the exposure compensation beside a
      frame's other capture data, and that data in a tooltip over a
      frame in the Library (a tester, 2026-12-02)
- [ ] History grouped by tool: a run of steps on one tool folded into
      one line that opens, so the timeline reads clean and nothing is
      lost
- [ ] Spektrafilm: Andrea Volpato's spectral film simulation, a
      physical model of exposure, development, printing, and scanning
      from measured emulsion and paper data rather than a LUT, with
      grain, halation, and diffusion as things that happen on the way;
      darktable has a module in progress derived from it. Ours would
      be a look of a new kind beside the LUTs, with the data pack
      fetched like a model, in place of the look stage rather than
      over it, as darktable advises. Waits on a read of the code's and
      the data's licenses, on darktable's module shipping, and on a
      port decision: GPU, and at what cost per frame. Asked 2026-10-18,
      and again as a user request (issue 255)
- [ ] The work-area fit (§500) tried on the Mac with a large and a
      side Dock and on Windows with a task bar at the top and two
      monitors of different scale; built from the sources, not run
- [ ] The long `run` and `develop_job` in `worker/` and `Look::run` in
      `roots/` cut into functions, a later round after the splits
      (§316, §318, §321)
- [ ] A `State` built without a window, so a test that touches only
      it runs off the window: unmeasured, a study first (§720)
- [ ] "Write the XMP, then the sidecar" is written four times:
      `write_file`, culling's unreject, the batch save, and sync
      (§720)
- [ ] A size report in CI: the files and functions over a line count,
      printed on every run and compared with master's, as a report
      and not a gate, so growth is seen when it happens; the five
      largest files are 4,700 to 6,500 lines (cull, index, edit's
      lib, the catalog reader, browser) and the first to split are
      startup and mask
- [ ] A missing camera profile said where the user looks: the
      status line, and a preset or a sync that would spread the
      missing name; the export's report says it. A profile that is
      there but will not read is still only in the log, and exits 0:
      it waits on its sentence (§373)
- [ ] A sidecar batch's writes a few at a time (four or eight) where
      the share rewards it, measured on a network share and on a Mac
      first (§498)
- [ ] The panel's look, refined as the editor grows (§14); in develop
      order on Develop, Crop, Masks and Retouch tabs since 2026-09-14
- [ ] The gamut op under AgX (§735): AgX keeps process 1's finish, a
      look table cut per channel at its entry and the output sharpen's
      hold. A trial (2026-11-22, CPU, sRGB) found no clear win: the
      op's top after AgX's rail changes nothing without a look and
      turns hue with one; the op in AgX's place takes about 5% of
      chroma from saturated colors with no look at all. Left as it is
      until a frame of the owner's clips under a look
- [ ] Export to a table (LUT) ICC profile the user loads; a matrix
      profile is in (discussion 193)
  - ProPhoto as a working space: no (§84). It stays an output space and
    an intermediate inside the operations defined in it
- [ ] A scene mode for the R, G and B curves: the color curves on
      log-encoded scene values before the display curve, in stops about
      mid grey, as a grading tool (what Resolve's log controls do),
      beside the display-referred curves and not in their place; waits
      on the scene-referred tail above, which decides where the curve
      sits
- [ ] The export destination from tokens, with the date and the
      frame's folder, so `~/Raw/2026/2026-10-22_shoot` exports to its
      twin under `~/Edited` (a pixls tester, 2026-10-22; the name
      pattern landed, §494)
- [ ] A list of marks so text and a logo go on one export; a plate
      or shadow behind text; a bundled font so exports match across
      machines (§157)
- [ ] Geometry in a sync, mapped through each frame's aspect and turn
      as masks already are (§156)
- [ ] A dropper for the luminance window's edges and a swatch of the
      color window beside its sliders (§158)
- [ ] The vibrance protection's skin window (§60, 55 degrees plus or
      minus 15) against the 10 to 59 degrees a pale face measured
      (§158): widen it or not; a change to existing edits
- [ ] A key that adds the selected frames to the export queue with
      the sheet's choices as they stand, as Ctrl+E exports them; the
      key is not chosen yet
- [ ] The export queue's rest (§213): a queued set reordered or sent
      elsewhere, and the queued frames marked in the strip and the
      grid; the Folder row, the list, removal, Export the queue, and
      Clear landed (§409, §416, §430)
- [ ] A dynamic contrast: one slider over Texture, Clarity, and
      Structure, each band's gain eased back where that band is already
      strong, so a flat area gains depth and a busy one is not crunched
      (discussion 95; Nik's Dynamic Contrast is the reference)
- [ ] A reference view: a frame pinned beside the one being edited,
      the panel live and the reference untouchable, drawn from the
      developed preview the thumbnails keep so it costs no second
      develop; a frame menu entry and a key to pin the current frame,
      the compare's split, replaced by pinning another, cleared by the
      key again, kept across frame changes and not across runs; the
      frame's own Original as the reference too, for a before and
      after side by side. Asked for to match color and exposure
      across frames (issue 339; pixls, 2026-12-02). A divider dragged
      across one picture, before on one side and after on the other,
      is the same view's second layout (issue 339, 2026-12-03). The full version,
      the reference redeveloped at the viewport's size and following
      a proof, waits for someone to ask
- [ ] A menu bar: File, Edit, View, Frame and Help through Slint's
      MenuBar, which the winit backend hands to the native bar on
      macOS and Windows (muda, already in the build; SLINT_NO_MUDA
      turns it off for a snapshot) and draws in the window on Linux;
      each entry a callback the window already has, its chord shown
      from the keys table so the menus and the help sheet never
      drift; the app menu with Quit comes with the backend. On all
      three platforms, the drawn bar on Linux included. Offered by a
      contributor, macOS first (discussion 89, 2026-11-12)
- [ ] The UI scale changed live, without a restart: the scale-changed
      event dispatched on the open window, then every cached size
      checked (the window fit, the strip's row heights, the viewport
      texture, the snapshot path), with the factor pinned in the
      screenshot tests. The §377 handler's dispatch is the machinery
- [ ] Adding to and taking from an AI mask made obvious: a mask holds
      shapes with Add and Subtract, so a brush stroke can add to a Sky
      mask or cut from it, and an experienced tester could not find
      the way; the Masks tab wants the next shape's entry under the
      mask it joins, with the mode in view. Asked 2026-10-18
- [ ] A Lightroom catalog macOS will not let us read says only
      "unable to open database file": say that macOS refused and
      where to allow it. And the in-place note of a catalog with no
      -wal is drawn in the warning's red though it reassures; both
      need words signed off (issue 368)
- [ ] The left pane's width kept for Library and for the Loupe
      apart: narrow while editing, wide in the Library for long
      folder names, where today one width serves both (discussion 59,
      2026-12-03)
- [ ] The zoom and the place looked at kept for each frame through a
      session, so going back and forth between two frames compares
      the same detail (discussion 311, 2026-12-03)
- [ ] Fisheye lenses: today every fisheye in lensfun is left out,
      since the distortion code assumes a rectilinear lens. First
      their vignetting and chromatic aberration from the profile, the
      projection left alone; then an optional straighten (issue 364)
- [ ] A setting changed by a held key and the wheel, a two-finger
      scroll, or a drag, its value shown over the picture, as
      Capture One's Speed Editing and RapidRaw's (issue 375,
      discussion 303); R, W, M, and O are taken
- [ ] The models kept with the data, not the cache, and carried
      over once at start: a Mac's cleaner tools empty Caches and
      cost a long download (issue 378); the owner's call
- [ ] The keys page's row for the backslash key reworded: a tester
      found the before and after only by trying it (issue 339)
- [ ] The left pane's gaps as a drag that wins: today a drag moves
      room only between a list cut short and one grown past its floor,
      so on a window where every list fits no gap is live (§603). The
      other door holds the two lists where the pointer leaves them,
      blank room under a short one, double-click back to automatic;
      same weights, one rule in the layout. Pick it up if the live
      gaps turn out too rare (2026-11-08)
- [ ] `sheet-open()` defined from `sheets-up`, one list in place of
      two; the every-sheet focus test made cheaper, 45 s today (§664)
- [ ] The Overlay vignette's tonal control (shadows only) and a lift
      of the middle to go with it (§721, discussion 170)
- [ ] A vignette's Amount is never reached in the frame at a high
      Feather: at Midpoint 0.5 and Feather 1.0 the corners get half
      of it and the edges' middles a tenth. Decide whether the corner
      should always get the full Amount; that changes existing edits
      (discussion 170)
- [ ] A center for the vignette: two sliders or a drag on the picture
      to move the shape off the frame's middle, as darktable has and
      Lightroom has not; the center kept as fractions of the frame so
      it sits on the crop
- [ ] Report a bug's order on a Mac, unverified: the log's folder now
      opens first and the form last (issue 301), but Finder may still
      come forward after the browser; one click on a Mac tells
- [ ] The CPU-only ONNX Runtime's download cut from 139 MB to the
      one library: the NuGet package's entries fetched by range, which
      wants a second path through the store's resume and budget (§778)
- [ ] `onnxruntime-intel-mac.yml` clones microsoft/onnxruntime, gone
      from GitHub since 2026-11: the Intel Mac library attached to our
      release still serves, but it cannot be made again until the
      source has a home
- [ ] The white balance's Auto button showing the preset last chosen
      from its menu: a tester took the menu for a drop-down and saw
      it "restore to Auto" (pixls)
- [ ] A Fast fill losing the device on an integrated Radeon (RADV
      Renoir, 27 GiB unified): lost 4.5 s into the UNet's run, the
      fill left unmade; whether a tiled decoder or a UNet not kept
      open avoids it is not known (pixls, a tester's log)
- [ ] Report a problem fills in the CPU on Windows on ARM and on ARM
      Linux, where it is left empty (the registry; no model name in
      `/proc/cpuinfo`)
- [ ] A Windows install for all users: an -AllUsers switch on the
      installer that elevates itself, puts the program under Program
      Files, and writes the common Start Menu folder, the machine's
      Path, the file associations under HKLM, and an entry under the
      machine's Uninstall key, with uninstall.cmd taking the same
      switch; today GREYCARD_PREFIX puts the files there and the rest
      stays the one user's. The setup (§619) is the one user's too.
      Asked again in discussion 178.
      Asked 2026-10-19. Two testers would rather unzip anywhere,
      as RawTherapee ships, than install: the zip runs in place today
      from bin\, and the guide says so; keep it beside the installer
- [ ] The Windows on ARM installer says it is for ARM and names the
      x86_64 one when run on an Intel or AMD PC; today it shows Inno's
      "does not support the version of Windows" (discussion 220). Low
      priority


#### Library

- [ ] A Lightroom, catalog, or pp3 import follows the other editor's
      own lens-correction switch (`crs:LensProfileEnable`, RawTherapee's
      lens section) instead of our default; the flag off on a lens with
      built-in corrections still means on, and no flag at all falls to
      the Lens corrections on new edits setting (§613)
- [ ] Move frames or folders between folders and roots: a drag onto a
      folder in the tree, and Move to folder on the menu, carrying the
      sidecar, the catalog row, the versions, and the collections; a
      folder goes as a sequence of frame moves with its subfolders made
      first and the source removed last, so a drive that fills or
      unplugs midway leaves nothing lost, and a name already at the
      destination asks whether to merge; a root on an unplugged drive
      stays listed offline and comes back when it is plugged in
      (issue 99)
- [ ] Geotagging from a GPX track: the camera's UTC offset, a manual
      offset for a clock left on the wrong time, a matching tolerance,
      the position written to the sidecar and the XMP, as digiKam and
      darktable do
- [ ] Folders opened outside every root looked at again as a root's
      folders are: opening a folder indexes it, but nothing passes over
      it afterwards, so when it is deleted its rows are never marked
      missing and stay in the index for good (§160's rule covers only
      what a pass reaches); a light look at those folders on the
      launch pass or the network poll, a gone folder's rows marked
      missing
- [ ] "Forget missing frames" on the Settings sheet, with how many and
      the oldest's date, so the missing rows go without the CLI's
      `--prune` (§160)
- [ ] The sort shown as a labeled control: today it is the arrows at
      the end of the filter's row, and a tester who found a shoot in
      reverse order found no way to turn it. Asked 2026-10-18

#### Engine

- [ ] A token from a sidecar's load that its save requires: says
      whether the sidecar was read from disk or is a default (§640
      and §645 were this mistake), and lets a save see that the file
      changed under it
- [ ] One maker-note container reader: `decode/style.rs` holds three
      TIFF readers, two BMFF walkers, and the Nikon header parsed
      twice, so a bounds fix on untrusted bytes is made more than once
- [ ] The window's horizon call (`greycard_core::horizon::horizon` in
      panel/crop.rs) moved behind the engine; a core op outside
      develop, so the layering test (§540) cannot see it
- [ ] The unwraps counted down: about 230 `unwrap` and 380 `expect`
      outside tests, most of them lock `expect`s in the engine and
      the rest in the window and the models; a lock helper that
      recovers a poisoned mutex, `?` with context where a Result
      already flows, and the count printed by the size report so it
      only falls (an outside review, 2026-11-02)
- [ ] The eight `too_many_arguments` allows a module-wide grouping
      would take: `worker::masks::On` moved into `ai` for the four
      rasters, the sync's profiles-and-probe pair, a row request
      through `rows` (§561)
- [ ] The sidecar written at the oldest schema that holds the edit,
      so an older build reads a newer build's file until a field it
      lacks is used; today a newer version is refused outright
      (migration.rs). Each migration step carries the release it can
      be removed in, checked by a test (an outside review, 2026-11-02)
- [ ] `greycard develop` through the stage list: the CLI's develop
      calls core ops in its own order (architecture.md), the one path
      outside `walk`; a `Purpose` for it, so there is one pipeline
      (an outside review, 2026-11-02)
- [ ] The export's finish on the GPU, or the reason it is not written
      down: the demosaic, CA, lens, Detail, dehaze, and sharpen run
      there since §600 and §607, but the finish stays on the CPU while
      the viewport runs its shader twin, which the parity test holds
      to the CPU; tiles at full size, with the CPU as the fallback and
      the reference (an outside review, 2026-11-02)
- [ ] The worker's `run` given an `OpenFrame` that owns what is owed
      to the frame on screen: `run` is 1,995 lines with three
      hand-rolled state machines, and each deferred phase costs about
      300 (an outside review, 2026-11-28)
- [ ] `Ai` cut down after its split into `ai/`: 65 fields, 11 of them
      test-only, `Side` repeating seven; a fill ledger, a short's
      state, and the sessions as structs of their own; a request
      struct for the raster chain's eight arguments; `fill_or_run`
      (347 lines) and `raster_of` (262) in parts; the 1024-or-512
      removal choice as named states
- [ ] `finish.rs` cut down: 7,902 lines, with a four-deep chain of
      12-argument functions (an outside review, 2026-11-28)
- [ ] An export written to a temporary name and renamed: a quit
      during a slow write leaves a cut-off file under the final name
- [ ] A conflict save moved off the UI thread: a read of up to
      256 MB, a parse, a folder listing, and a second synced write,
      on exactly the slow share (an outside review, 2026-11-28)
- [ ] Three copies joined in some orders leave a turn owed that
      another order clears: the meta join keeps the newer copy's
      stamp where both hold one value, and loses where a turn came
      from (§764; 2 walks in 400)
- [ ] A sidecar's kept copies shown and opened in the window; today
      the cap of four removes the oldest with no word (an outside
      review, 2026-11-28)
- [ ] The highlight fill's trainer in the repository, since its
      weights ship in every binary (§719), and the X-Trans trainers'
      Python environment pinned (an outside review, 2026-11-28)
- [ ] Draft translations marked in the language picker (an outside
      review, 2026-11-28)
- [ ] One memory policy: the shelf budget, the focus stack, the
      denoiser's tiles, and the remove each size themselves, HDR and
      panorama check no room, and unified memory is told from
      discrete two ways (an outside review, 2026-11-28)
- [ ] The process stamp decided before 1.0: any slider move stamps
      the current process on a state, against "until its owner
      updates it", and a stamp once written stays (an outside review,
      2026-11-28)
- [ ] A fuzz target that reaches the decode and its sparse readers;
      none under `fuzz/` does (a review, 2026-11-28)
- [ ] The lens database's fetch given a timeout, a size cap, and a
      hash (an outside review, 2026-11-28)
- [ ] History's step labels are an English protocol under eleven
      translations; a step named by a key (an outside review,
      2026-11-28)
- [ ] The three durable-write variants made one (an outside review,
      2026-11-28)
- [ ] Slint enums where the window passes strings and ints (an
      outside review, 2026-11-28)
- [ ] The engine's test-only seams (`by_test`, 246 of them) counted
      down, and the viewport's 112 `Params` lanes given a layout
      check (an outside review, 2026-11-28)
- [ ] Samples below black kept through the demosaic: measured (§549),
      the clamp lifts the darkest 1% by 3% at ten stops under white
      on an ISO 1250 frame, under one raw unit, and dropping it would
      rework four demosaics, the CA passes, and the denoise's
      transform. Waits on an ISO 12800 frame with true black in it;
      `examples/below_black.rs` takes the table again
- [ ] The mosaic's noise line, what is left (§694): texture confined
      to a band of shadows still reads high, and two X-Trans frames
      read 10 to 20% under their grain
- [ ] The profiled denoise's Strength reaching its wavelet stage,
      which runs at its own strength whatever the slider says, so the
      low end leaves the mottling and color noise it asks to keep;
      the default renders as now, other stored values move, so it
      needs a look at renders first
- [ ] A mix with the original for the profiled denoise, as the
      learned one's Luma and Chroma: weighed against a lower
      Strength, which keeps edges better at the same grain
- [ ] `stack.rs` and `register.rs` warps: rows written the way the lens
      correction's were, with captured models re-read per pixel; the
      lens gain (§165) says they are the next place to look
- [ ] The X-Trans CA correction's shortfall against Bayer's (86% and
      98% of the error left where Bayer leaves 80% and 90%, §343): the
      green the resample reads is the limit, a demosaic's green gains
      0.4-0.9 dB in experiments; a sharper green that uses the red and
      blue around each site as Markesteijn's first step does, at a
      cost the correction can carry, then the vote again (the
      stand-in's 0.77 under-read; a gain and votes on the sites were
      both measured and not kept); a GPU version if the CPU's 0.65 s
      becomes what a develop waits on
- [ ] The noise estimate on a frame of texture with no flat area, on
      any mosaic (§331)
- [ ] The X-Trans demosaic blended with a plain one where the picture
      is flat, as the Bayer dual does: flat noise reads axis-aligned
      on X-Trans (0.72 to 1.09 against Bayer's 1.5 to 1.8), a faint
      maze. Measured in an experiment: the anisotropy gone, 0.2 to
      0.85 s a develop, edges 1 to 4% softer. Deferred: it is not what
      testers see in texture, which is the sharpen (discussion 264)
- [ ] The X-Trans denoiser, what is left (§731): fp16 copies for Core
      ML, and a tier's fetch taking only the network a library needs
- [ ] A merge of X-Trans frames under the learned denoiser tried on a
      real bracket, and a focus stack's memory with it measured: the
      190 bytes a pixel is Bayer's (§756)
- [ ] A GPU X-Trans demosaic, if the CPU's 0.6 s on 40 MP becomes what
      a develop waits on (§322)
- [ ] Per-camera hot pixel defect map. Waits on a place for per-camera
      data and a way to take dark frames in (§13s). It is the only
      sound cure for defects that come in pairs, a site and the one
      above or below it of another color: about 170 pairs on a 45 MP
      frame at ISO 6400 reach the learned denoiser and leave colored
      specks (issue 269). In one frame a pair cannot be told from a
      sharp star split between two sites; a rule that repaired pairs
      was built and taken back for that, and
      `a_sharp_point_split_between_two_sites_stays` holds the line.
      A map could also be built with no dark frame, from sites that
      stand out in the same place across a shoot's frames
- [ ] A per-photo switch for the hot pixel repair in the edit schema,
      since a misfire (a colored point light one site across on busy
      texture) has no escape in the editor; only the CLI turns it off
      (§229)
- [ ] The hot pixel others test counts a neighbor as lit by ratio and
      sigma alone, so a defect's own bleed into the next photosite
      (about three percent of its excess) spares it; ask the excess to
      be a fraction of the candidate's, measured on the lanterns' one
      recurring site (§229)
- [ ] The sharpen's corner radius offset. Waits on a per-lens notion (§21)
- [ ] Segment highlights' rebuild modes. Waits on a frame that shows the
      need (§13o)
- [ ] Exact denoiser tiling, only if a memory budget demands it (§13p)
- [ ] The 5x5 patch at high ISO, only if a print prefers it (§13v)
- [ ] A tool for a broad out-of-focus color cast: §61's lavender bokeh
      discs, which the defringe cannot reach because the cast is wider
      than any local mean it takes (§74)
- [ ] Nikon High Efficiency, after the build feature (§266): Adobe
      DNG Converter's decode of the eleven frames against ours, which
      settles the curve above 1000 DN and the 3% magenta midtones;
      the report on dnglab/dnglab#835; the decoder read against the
      standard (§176); HE* from a Z8 or Z9. Waits on a Windows or Mac
      machine for the converter
- [ ] Nikon High Efficiency in the published builds: the JPEG XS
      patent pool charges per copy and exempts nothing (§176); the
      macOS system decoder is the one way around it, and a slim one:
      Nikon's stream departs from the standard (vendor bytes in its
      capabilities, a longer picture header, three bytes a component)
      so a conforming decoder should refuse it, and would return the
      four components, not the mosaic; Apple's RAW engine, if it
      opens the file, gives a developed picture with no mosaic. A
      probe to run on a Mac is kept in the captures of 2026-11-29
- [ ] Canon Dual Pixel RAW's second image read for highlights: it is
      one half of each pixel, a stop darker, so the first stop over
      the clip is measured where the summed image clipped. rawler
      parses the dual track and decodes it only through a
      process-wide environment switch (`RAWLER_CRX_RAW_TRAK`), so
      first a decode parameter upstream; then alignment, the
      half-image's falloff, and a blend held to the clipped regions
      and eased where the picture is out of focus (parallax). CR2
      ignores the index. Wants frames with blown highlights; RawDB
      has R7 dual files (discussion 59, 2026-11-14)
- [ ] The learned denoiser on a camera-merged raw (an Olympus or OM
      System High Res Shot, marked by maker-note tag 0x0804): the
      merge leaves noise correlated across neighboring sites of a
      color (0.3 to 0.5 at one step), which the model was never
      trained on and keeps as texture, removing 12 to 60% where an
      ordinary frame loses 75 to 85%; our noise measure also reads
      two to three times low on it, a symptom of the same. Denoising
      a 2x2-binned mosaic and bringing it back removed over 90% in a
      trial; the other way is weights trained on correlated noise.
      The profiled denoise copes better meanwhile (issue 278)
- [ ] The profiled denoise on a picture (a JPEG, a TIFF): it works on
      RGB where the learned tier wants a mosaic, so a picture could
      have it, luma and chroma both; the section says "raw only"
      today (§602, 2026-11-07; wanted 2026-11-14). A picture carries
      no noise model, so one is measured from its own flat areas,
      after the camera's tone curve and its own smoothing
- [ ] The models' adapter checked for a CPU type as the window's now
      is (§374): ONNX Runtime's WebGPU provider picks its own adapter
      through Dawn, and on a machine whose only Vulkan adapter is
      lavapipe it may run the models as software shaders, minutes a
      frame; the CPU provider is the right one there. Unverified
      either way; a run under VK_DRIVER_FILES naming lavapipe alone
      with a model fetched says which
- [ ] dxil.dll's own terms in the notices: ours is 1.8.2502.11,
      signed by Windows and in no DXC release on GitHub, so likely the
      Windows SDK's; the notices say whose it is and no more (§660)
- [ ] cargo-about from a pinned prebuilt binary where one exists, in
      place of a build from source behind a cache (§660)
- [ ] Split symbols kept for each release, so a stripped build's
      backtrace can be named (review, 2026-11-11; the read-only tokens
      and SHA256SUMS are §657)

#### Immich

- [ ] Check that Immich reads greycard's XMPs from an external library:
      which fields land (keywords above all) and whether it writes back
      into the sidecar; an Immich in a container over a copied shoot
      (§195)
- [ ] A post-export command in an export preset, run with the exported
      paths, so `immich upload` (or any other tool, a Flickr uploader
      among them: issue 265) takes the developed picture; the destination folder for a watched library is the
      pool's naming-and-destination item. Waits on the XMP check (§195)
- [ ] Edit in handing a raw-taking app a raw we cannot read, an
      unknown camera's: the hand-over needs no decode (PR 322's
      thread)
- [ ] An export's encode and write timed in the log beside the
      develop's stages: about a second a frame at 45 MP is unsaid
      (issue 425)
- [ ] Edit in, the rest of it (§499, §577): the edited TIFF's watch
      kept while the file is listed rather than an hour; what a raw
      tool writes back (PR 323) in the guide; a DNG any app writes
      within the hour is taken, Lightroom's Enhance among them; a
      slow share starts the app late with nothing on the status
      line; a hand-over is forgotten when greycard closes midway.
      Try the Mac launch on the machine
      first: nobody has run PR 322 there, and an app already running
      gets none of the arguments (issue 208)
- [ ] Edit in on the picture itself, for a TIFF, PSD, JPEG, or PNG:
      a second entry an app, chosen at each send and never a
      setting, that hands over the file and no copy, so layers stay
      and a print makes no file (discussion 324, issues 345 and 346;
      Lightroom's Edit Original). The other app writes, we never do;
      its save shows through the watch Edit in has. Never for a raw.
      Our edit is not in what the app sees and still lies over what
      it saves, which the entry must say; the words are the user's
- [ ] A radius in the sensor's pixels (§796) for the merges it leaves
      at 1: an HDR or panorama we make from High Res frames, and
      Panasonic, Sony, and Fujifilm pixel-shift files, which wait on
      the decoder telling them apart
- [ ] A fringe wider than Defringe's Radius 5 reaches, as one tester's
      lens makes on a single frame and its merge alike (issue 355)
- [ ] A DNG from a raw pre-processor that has corrected the lens,
      corrected again by our profile: PureRAW 6 warps for distortion
      (0.5% at the corners of six M11 frames) and says so nowhere in
      the file, only who wrote it (Software) and that it is linear.
      Start such a frame with the Lens section off, the choice still
      the user's; waits on a frame converted with the tool's optical
      corrections off beside one with them on, to see whether anything
      tells the two apart
- [ ] A plugin protocol, after 1.0 and only on demand: an executable
      given a rendered file or a mask over JSON on stdin and stdout, a
      process boundary rather than in-process code, so a plugin's
      license and crashes stay its own
- [ ] A paragraph in `where-greycard-fits.md` on greycard as the raw
      developer for an Immich library. Waits on the XMP check (§195)

#### Nice-to-have

- [ ] A loupe over the picture, as Aperture had: a round glass that
      follows the pointer over the fitted picture or a tile, at a
      magnification the user picks, for checking focus and noise
      without zooming the whole view (pixls, 2026-11-29)
- [ ] What a tile says under its picture chosen by the user: the
      size in pixels, shutter, aperture, ISO, lens, as Lightroom's
      grid view options have them (pixls, 2026-11-29)
- [ ] Sample points kept on the picture: a click pins a point, one or
      several, and its values follow every edit, in a unit the user
      picks (percent, 8-bit sRGB, lightness), as RawTherapee's
      lockable color picker has them. The histogram's readout follows
      the pointer only today. Asked for to set a grey wall to a known
      value when photographing artwork (issue 277)
- [ ] Flexible dual monitor support; color management per display.
      Testers' first version (discussion 235, 2026-11-28): a second
      window with the open picture alone, its own zoom and pan, the
      crop's handles on the main window and the result on the second;
      later the grid, the lightbox, or a reference photo there
- [ ] The Navigator shows the cropped result while the crop frame is
      dragged, a second size to judge it by, as Lightroom does (issue
      275, 2026-11-29)
- [ ] The crop frame easier to take hold of: an edge is grabbed along
      its whole length today, but a tester found only the corners
      (reddit, 2026-11-14); measure the edges' reach, widen it, and
      show the resize cursor over it; the corners too, which
      answer only within 10 px, fiddly on a trackpad (issue 401)
- [ ] Level quicker to reach in the crop: a key for it, and a drag
      with a modifier or the right button that draws the ruler
      without the button first (reddit, 2026-11-14)
- [ ] A picture extended past its edge by the fill: something cut
      off at the frame's edge, or the corners a turn or a perspective
      leaves empty, made up from what is beside them. Rests on the
      crop past the edge below (the empty area is the fill's area)
      and on a model that can make content with picture on one side
      only, which the removal model was not trained for; made at the
      raw's own resolution and noise or it shows (2026-11-14)
- [ ] A crop past the picture's edge after a perspective or a turn,
      the empty corners kept for a pixel editor, and a scale beside
      the perspective sliders to bring back what was pushed out, as
      darktable has (discussion 149, 2026-11-14)
- [ ] Perspective fit automatically from the picture's own lines,
      as darktable's rotate and perspective does (pixls, 2026-11-23)
- [ ] Stretch's and Shear's sliders finer near zero: the range is
      ±140 for a Lightroom import's sake, and a hand's use is under
      25 (§803, PR 336)
- [ ] An anamorphic desqueeze: the lens's squeeze typed in or picked
      (1.33, 1.5, 1.8, 2.0), stretching one axis exactly, apart from
      the perspective's aspect adjust (issue 212)
- [ ] The generative remove on a card too small for it (a 4 GB card
      has Fast and Best greyed, §646), measured 2026-11-15: the fp16
      UNet holds 5.0 to 5.3 GiB on the card whatever the tile, so
      nothing fits 4 GB there. An 8-bit UNet (MatMul weights, a second
      2.9 GB file) runs on the CPU in 5 to 10 GB of RAM, 37 dB from
      fp32, minutes a fill, and on a 6 GB card at full speed inside
      both parity floors; 4-bit fails them. A CPU branch in `Remove`
      with a RAM check, and the file in the registry (issue 153;
      asked for again on a 4 GB card, issue 316)
- [ ] A fill too large for the card, refused before the card's budget
      is first read (§799): today that one waits for the walk
- [ ] The two fill words of §799 (too large for this card; Patch at
      work on it) signed off
- [ ] The window's loan (§786), what is left: an export from the
      window lending as a removal does; the loan kept over a slider
      move or a stroke where it now goes back and out again; and the
      figures from a real 8 GB card. Waits on the reporter of issue
      310
- [ ] The crop's numbers shown so one can be typed (discussion 59,
      2026-11-12; issue 221). And what §782 left: a frame whose crop
      was not laid named in the status line, which waits on its words
- [ ] A Lightroom Classic 16 catalog read: its schema is not one of
      the two we take, so the import's button stays off (issue 268);
      wants the schema number from a log and a small catalog made by
      16 to compare against 15.5's
- [ ] The window told from another app's by GNOME: one tester's
      shows Remmina's icon and is grouped with it (issue 294, Ubuntu
      20.04 on Wayland); how it was installed and started not yet
      known
- [ ] A `{lens}` token and other EXIF fields in an export's and an
      import's names, the camera's model alone, the last digits of
      the camera's file name, and the file's date chosen over the
      capture date (issue 382)
- [ ] A second pass over the roots once the launch's watch is up, and
      over a root back from a lost disk; a watch that fails to start
      retried, not only logged (after issue 398)
- [ ] The log kept longer: a couple of days' sessions, not the last
      four (issue 398)
- [ ] The grid header's filters chosen by the user, so one never
      used takes no room (discussion 59)
- [ ] A setting for which lens source From the file prefers, lensfun
      or an LCP (issue 386)
- [ ] A key that steps frames while a slider or the crop holds the
      arrows (issue 387)
- [ ] The export's Folder row offers the frame's own folder again
      once a folder was chosen (issue 389)
- [ ] A DNG that carries the edit to another program (issue 352)
- [ ] A quick region for the scopes on any tab, no mask made, with a
      key to turn it on and off (discussion 59)
- [ ] A setting to show our own develop in the grid for a frame not
      yet edited, in place of the camera's JPEG (discussion 385)
- [ ] A lens named by hand for a frame whose file names none, a
      manual lens, written as the export's LensModel (issue 343)
- [ ] The grid's Exported mark telling a stale export from a current
      one, or a filter for it, now that a record knows (§817)
- [ ] With the Name's folders (§792) the Name
      wants the date's parts as tokens, `{yyyy}`, `{mm}`, and `{dd}`
      as the import has them, for a year and month tree (issue 297)
- [ ] A new frame read off the card once at import: its probe maps
      and reads the whole ORF or NEF, then the copy reads it again; a
      TIFF-directory head for the probe, or the probe taken from the
      landed copy (found with issue 317)
- [ ] A touchpad's pinch zooming the picture, and its sideways scroll
      panning it, on GNOME Wayland: one tester's pinch does nothing
      and the scroll pans up and down only (issue 296, Ubuntu 20.04);
      Ctrl with the scroll zooms. Unverified here
- [ ] A radial mask's outline drawn where it acts under a keystone:
      it assumes square axes, so its far side is off at a strong
      tilt; wants the ellipse mapped through the perspective (found
      at issue 291)
- [ ] A mask renamed by a double-click on its row in the list; today
      only by the name field of its section (issue 285)
- [ ] A crop's History row says its size, "Crop (2400 x 1799)", so
      one crop step is told from another (issue 221, 2026-11-28)
- [ ] A question to answer: what a middle click's sync should do
      with masks. Today it takes the last sync's or paste's checks:
      all, none, or the clicked frame's masks of the same names as
      the ones last checked
- [ ] Refine edge steps between 0 and 1%: off, then the edge fit over
      its smallest reach, which smooths a speckled range mask at once
      (discussion 59, 2026-11-12); waits on a measurement
- [ ] Camera tethering
- [ ] Red-eye correction (issue 175): click an eye, or the eyes found
      by the Parts mask, and the red pupil goes dark and neutral
- [ ] AI upscaling
- [ ] Idea: AI color grade matching to a reference
- [ ] Learned highlight reconstruction, for 0.13.0 (§719): a small
      model trained on unclipped frames clipped by the benchmark
      (§677), 0.063 there against opposed's 0.093 with no channel
      left, and preferred by eye in the blind rounds. Ported in steps: a Python
      oracle with synthetic fixtures, the clip codes, the region
      analysis, the network, and the synthesis in core, and the
      engine's stage, the edit's field, and the rounds that deliver
      it, and its switch in Light. Left: the timing pass on real
      frames at 24, 45, and 100 MP, an X-Trans score, words for an
      edit naming a version the build lacks (and exit 2 from the
      CLI), no "at work" on a frame with nothing clipped, and the
      switch drawn dimmed while Light is off. It
      invents, so it is an option, off by default; the classical fill
      stays the default
- [ ] The learned highlight fill is hidden (`GREYCARD_HIGHLIGHT_FILL=1`
      shows its switch). hl-2 keeps hl-1 to regions the training
      reached (§719 1f) and waits on a blind round by the owner. Left
      for model work: a small sun disc, a sky through branches, and a
      blotchy sky in far pieces; a retrain at whole-frame scale on
      real brackets
- [ ] The learned fill's range shift drifts under a lens correction:
      Highlights and Whites read the range up to 0.19 stops off on a
      heavily clipped frame with strong distortion and vignetting,
      0.03 under a DNG warp. Exact: the fill's change carried through
      the geometric stages to the guide's tap (§719)
- [ ] A generative fill trained for clipped highlights: the frame
      darkened two stops so the clip is a flat patch in an ordinary
      picture, a fill model trained to paint it, pairs made by
      clipping well-exposed raws; the object remover failed at this
      because it is trained to remove. Judged by eye, blind, not by
      error against the truth; an option like the generative remove.
      After the learned fill ships, and beside it, for clipped regions
      with real structure (clouds, fabric, faces); needing a GPU is
      accepted. A 16 GB card can fine-tune an existing fill model in
      about a day a run, or train a mid-sized feed-forward one from
      scratch on crops in several; a pretrained base's license and
      data want vetting, as the remove's did. First trial: a
      feed-forward fine-tune in a log-encoded space on the regions the
      learned fill marks large and textured, judged blind against it;
      the result cached so the view and the export agree
- [ ] Highlight fills judged blind by eye beside the benchmark's
      error: no fill can match what the sensor never recorded, and
      the smoothness bar may reject fills that look right
- [ ] Maybe: MCP
- [ ] A mask's Grain with its own Size and kind (§752)
- [ ] A picture with a grey ICC profile read by its curve, not as
      sRGB: it changes how such pictures already in a library develop
      (§751)
- [ ] Dot Gain 20% as a grey export space, once its curve is compared
      with the profile it is named after (§751)
- [ ] A Depth mask: built over a depth map a model estimates
      (Near, Far, and their fades), and hidden until its model is
      hosted: the registry's two URLs want their commit and DEPTH
      moves from UNLISTED to MODELS. Waits on where the weights
      live. Still to build: a phone's embedded depth where the file
      carries one (issue 217). The map is what a depth blur needs too
- [ ] A plain blur: a Gaussian blur slider in a mask and in Develop,
      for softening a background by hand (a tester, email)
- [ ] Lens blur: a blur by depth with a chosen focus distance and
      aperture, highlights opening into the lens's discs, over the
      Depth mask's map; asked for by a tester for portraits, in
      Develop or under a mask (email, 2026-11-29)
- [ ] A panorama from pictures (JPEGs, TIFFs), not raws alone, for a
      set whose raws are gone (a tester's email, 2026-11-29)
- [ ] Maybe: a Fill painted but not generated kept in the sidecar, as
      a row in the list marked not made, so its strokes survive a quit;
      build it if strokes lost at quit are missed
- [ ] Bloom: a soft glow around the highlights
- [ ] Halation: the red glow film gives a bright edge, as an effect
      of its own beside the grain
- [ ] Diffusion: a mist filter's veil, the highlights spread wide and
      the contrast eased, apart from Bloom's tight glow
- [ ] Light leaks: warm light spilled in from an edge, its place,
      color, and strength chosen, made in the program and not from
      scanned overlays
- [ ] Film burn: the overexposed, color-shifted end of a roll across
      part of the frame
- [ ] Borders: a film rebate, a plain mat, or a rough edge around the
      export, the picture scaled inside it or the canvas grown
- [ ] The effects as one section beside Grain (Bloom, Halation,
      Diffusion, Light leaks, Film burn), each in a mask as Grain is
      (§752), and drawn at the picture's scale so an export of any
      size matches the view

#### User Requests

- [ ] MIDI Controller support
- [ ] A second key for the Original at its own geometry, uncropped
      and unturned, with the view fit while it shows (issue 198); it
      needs a develop of its own, the kept Original being the edit's
- [ ] An export that leaves out the location alone and keeps the rest
      of the metadata (discussion 147)
- [ ] Lens lines the matcher still crosses: Nikon AF, AF-S, AF-I,
      and P; Sigma's DG DN against DG HSM and its Art, Contemporary,
      and Sports; Samsung/Schneider D-XENON onto other mounts; and
      whether Pentax's F and FA Macro 100 share the D FA's optics
      (issue 197)
- [ ] PEF past the K-1 and K-3 Mark III: an older body, and a Pentax
      camera style reader (issue 197)
- [ ] An export names a lens picked by hand even with the correction
      off, so a stand-in profile's name goes out as the lens; and a
      source's LensMake is kept beside a LensModel we fill, where
      they may disagree (§737). The owner's call
- [ ] The filter bar's Kind row shown disabled, not hidden, where
      the frames hold one kind (discussion 59, 2026-11-22)
- [ ] A `{total}` token in the import's and the export's Name, for
      "3 of 40", and renaming files already in the library by a
      pattern (discussion 59)
- [ ] An export color space "as shot": the camera's setting for a raw,
      the file's own profile for a picture (a pixls tester,
      2026-11-22)
- [ ] AVIF and JPEG XL as export formats (a pixls tester, 2026-11-22)
- [ ] A Feather on the learned masks, beside Refine edge (a pixls
      tester, 2026-11-22)
- [ ] A mask's Detail with its own sharpen radius and threshold, and a
      denoise in a mask (a pixls tester, 2026-11-22)
- [ ] SHARPEN's Radius past 2, to 3 (discussion 194)
- [ ] A mask's fourth distinct Output sharpen setting said in the
      window, not only the log (§736)
- [ ] A crop held to a longest side in pixels, to judge what
      resolution a tight crop leaves, as RawTherapee has (discussion
      194)
- [ ] Turn the picture by dragging on it in the Crop tab, as Lightroom
      does (discussion 59)
- [ ] A key for a named export preset (discussion 59)
- [ ] HEIC/HEIF as pictures: HEVC is patent-encumbered, so nothing of
      ours ships a decoder; macOS through ImageIO, Linux and Windows
      through a libheif found at runtime and loaded by name as ONNX
      Runtime is, a file skipped with a log line where none is; AVIF
      beside it from a pure-Rust decoder
- [ ] A toolbar of common actions, the set the user's, with the
      menu bar (pixls, 2026-10-22)
- [ ] The toolchain that rendered an export embedded in its metadata,
      so opening the export can find the source and reapply the edit
      (pixls, 2026-10-19)
- [ ] Saturation in the shadows or the highlights alone, with the
      hue held (pixls, 2026-10-24)
- [ ] Structure's strength judged on real frames (§507): +100 reads
      as about Clarity +35; the gain is one constant (1.5; the review
      suggests 2.5 to 3, or epsilon 0.1 with 2)
- [ ] A default preset applied to every frame on its first open, so
      the tools a user never wants start off (pixls, 2026-10-24;
      asked again as a saved baseline, discussion 59, 2026-10-30).
      The display curve with it, so AgX can be someone's default
      before it is everyone's: an edit then has to write its curve
      from the first change, and a sidecar without one stays per
      channel (2026-11-14)
- [ ] The parametric curve's three dividers show where they sit as
      numbers and take a typed value, beside the drag on the graph
      (2026-11-14)
- [ ] ART's `.arp` profiles, what the reader leaves: its black level
      (a slider of ±2, times 2000 of RawTherapee's) and its Saturation
      tool named, not carried; the offer and the sheet say RawTherapee
      for a folder of `.arp` alone, which waits on words
      (pixls, 2026-10-24)
- [ ] The clipping warnings as a pair of plain buttons, with the
      toolbar (pixls, 2026-10-24; issue 227)
- [ ] A color negative photographed with a digital camera inverted:
      the film base sampled as the white point, each channel turned
      about it, a curve per film stock later (pixls, 2026-10-28). The
      inversion a stage of its own before the tone tools, so Highlights
      still lightens the highlights of the positive; swapping the
      black and white points, as C1 and Lightroom make one do, turns
      every slider round (reddit, 2026-10-31; issue 244)
- [ ] The Finder's reopen of a running greycard (a Dock click with
      the app open) brought to the running window; it comes as an
      Apple event winit does not deliver (§504)
- [ ] The download progress shown where it cannot be missed while a
      dialog has the window greyed out (discussion 51, 2026-10-28)
- [ ] A fill from the near surround only, so a logo on a red button
      does not take the blue round it, and a repeated object is not
      drawn again (issue 54, 2026-10-29)
- [ ] A smaller remove brush, and a selection redrawn rather than
      started over (issue 54, 2026-10-29)
- [ ] A mark when a remove's region is filled below full resolution
      (issue 54, 2026-10-29)
- [ ] The status area clear of the picture, or dismissable; the scroll
      bars at their hovered size always; the Export sheet's text crisp
      at 1080p (discussion 51, 2026-10-29)
- [ ] Subject's edge through hair under an extreme correction: the
      matte is made on a 1024 square and brought up to the frame, so
      wisps and locks come out as a soft band with a light fringe
      against a background pushed near black. A second pass at full
      resolution along the edge band, as Sky's twice-size pass does
      for wide frames (discussion 51, 2026-10-29)
- [ ] The rest of the close on a Mac's Quit, which ends the process
      from the event loop: the title's send, an import's stop, the
      worker's stop, and the index's close moved into the loop's
      exiting hook (§449)
- [ ] The library and the caches placed where the user says, off the
      system drive (discussion 51, 2026-10-29; the folders open from
      Settings since §484)
- [ ] The mask section's name field and its Show mask and Invert row
      do not share a left edge; a mask's row deletes with a bin and a
      shape's with an x: one edge, one glyph (discussion 51,
      2026-10-29)
- [ ] Luminance, hue, and chroma ranges in one mask shape with a curve
      for each, and chroma as a range rather than a floor, as ART's
      parametric mask; today it is a Luminance and a Color shape under
      Intersect (discussion 59, 2026-10-30)
- [ ] A pivot for Contrast, so it turns about a chosen grey rather
      than the middle (issue 56, 2026-10-30)
- [ ] A preset dragged onto a group's header or into its rows moves it
      there, beside the right-click's Move to group: a drag past a
      threshold so a click still applies, a drop on a folded header
      counted, a drop on Favorites as the star, and the list's pane
      creeping when the drag nears its edge (2026-11-06)
- [ ] The open frame changed within a selection without letting the
      selection go, as Camera Raw's Alt+click and Lightroom's click on
      a chosen frame do (issue 110, 2026-11-09)
- [ ] Edits made to every selected frame as they are made, the
      sections chosen once (issue 110, 2026-11-09)
- [ ] Dust and scratches on a film scan found and healed in one go,
      each spot listed so a wrong one can be removed or redrawn; the
      camera-scanning workflow alongside digital raws (reddit,
      2026-10-31)
- [ ] Refine edge at full resolution (§503): the fitted a·Oklab+b
      sent to the finish and the shader and applied per pixel, so the
      edge is finer than the 2048 grid's 4 px at 45 MP and a Sky's
      wide raster keeps its detail; and the filter off the window's
      thread while a slider drags
- [ ] The guide's worked example of each fade (Feather, Flow,
      Luminance, Color), numbers checked against the code
      (discussion 59, 2026-11-01)
- [ ] Drawn shapes as masks: a polygon and a curved path with a
      feathered edge, inverted and combined like the rest
      (discussion 59, 2026-11-01)
- [ ] The develop's base kept on disk, so a frame left and opened
      again on a small card is quick without its neighbors' bases
      held in memory (discussion 59, 2026-11-04)
- [ ] A mask's edge tools beside Feather and Refine edge: grow and
      contract by a radius, a blur, and the holes filled, each on a
      shape and on the whole mask (discussion 59, 2026-11-04)
- [ ] Crop's rows folding under "One section open at a time" like
      the rest (discussion 59, 2026-10-30)
- [ ] Fit and 100% in one click both ways: the Fit button and the
      navigator go back to the last scale, and a click on the picture
      toggles under every tool (discussion 59, 2026-11-04)
- [ ] A tablet in hand: the brush's size set without a wheel and seen
      while its slider drags, the pen's pressure on the flow, and the
      shortcuts a pen can reach (discussion 59, 2026-11-06)
- [ ] A luminance curve beside the channels', bending the tone and
      leaving the color; kin to the master curve on a norm
      (discussion 59, 2026-11-09). Asked for again as the stand-in
      for darktable's tone equalizer, with more bands than Light's
      three (reddit, 2026-11-23); a per-band equalizer preferred to
      the curve (discussion 59, 2026-11-30)
- [ ] A learned denoiser's answer the same fresh and from its disk
      cache: the cache's 16-bit store rounds it, so a first develop
      and a later one differ by up to 6 levels of 255 in the shadows;
      the fresh answer through the same rounding, or floats in the
      cache. Changes one path's pixels: the owner's call (§761's
      timing, 2026-11-28)
- [ ] Every cache cleared from Settings, as the thumbnails' is: the
      denoiser's kept results (linear DNGs, up to 8 GB), saved masks,
      and fills, each with what it holds and a Clear; a tester asked
      for the denoiser's to go after an export (pixls)
- [ ] The denoiser's disk cache sized for a shoot: 8 GB holds about
      70 frames at 45 MP, so an export of 300 runs the network again;
      and its write off the export's path
- [ ] An export from the window borrows the window's denoiser, Sky,
      and fill sessions; today it loads a second copy of each beside
      them, twice the card's memory on a small GPU
- [ ] An export batch timed in the window's own queue and on a small
      or integrated GPU, where a tester's job took days (discussion
      59, 2026-11-06); a batch from the command line is timed (§761)
- [ ] Low: a window listing all of a file's metadata, the maker
      notes' named values among it (whether the flash fired cannot be
      told from METADATA today); read-only first, the editable fields
      after (2026-11-15)
- [ ] The IPTC fields kept per frame in the sidecar and written into
      exports, GPS with them (issue 106, 2026-11-09; the author and
      the copyright for every export are §652 and §658). The fields
      asked for and not yet in (the caption and the location are):
      headline, usage terms, copyright URL, creator, and the
      creator's address, email, and web address; and by a second
      tester the model's name and age, and the model and property
      releases (2026-11-15). Open: the whole IPTC Photo Metadata
      Standard, or a chosen set
- [ ] A linear DNG among the export formats: the frame demosaiced,
      denoised, and lens-corrected, before the edit, for another
      editor to take; the merges' writer does it already (issue 352)
- [ ] Keywords written into exports (`dc:subject`), and a `{title}`
      token in the export's Name; open: what the token is for a frame
      with no title (discussion 147, 2026-11-28)
- [ ] The camera's rating taken again on request, for frames that
      already have a sidecar: one action over a selection, which a
      photographer who rates in camera after a first look asked for;
      and a camera's rating read from a JPEG as from a raw
      (issue 276, 2026-11-30)
- [ ] The camera's stars, what §776 left: with sidecars off and a
      library from before, a row that a sidecar or XMP rates has its
      raw's head read at every listing, which a pass reading every
      empty row once would end; a frame with neither row nor sidecar
      has its head read twice, for the stars and for a lift (§775),
      which one read in core could serve; a load that read the stars
      does not hand them to the index
- [ ] An XMP greycard has not read, meeting a rating given here: it
      is laid over the rating whatever was set (§124); fill only what
      was never set here, by the stamps and no clock. And a frame
      with both `IMG.CR3.xmp` and `IMG.xmp`: one is read and written,
      the other left stale; a mark for each, or one file chosen for
      good. Both the owner's call (issue 229; the branch
      `issue-229-wide` and its review hold a first try)
- [ ] A toned monochrome look (sepia, a split tone) passing a
      saturated color's part outside sRGB with its color, as a grey
      look did: told by its output varying little at one luminance;
      a Fujifilm Sepia match is fitted as color and needs the fit's
      side too (issue 232)
- [ ] A Monochrome look fitted before 0.12.0 is a color table and is
      never offered a refit: flagged in the Camera match sheet where
      its group now reads as monochrome (issue 232)
- [ ] A root on a bare mount point dimmed in the window: its look
      has no connection to the library's recorded mount points
      (§771, issue 231)
- [ ] The frame count a run's first two minutes log every ten
      seconds taken out again, or kept to the first span. Waits on
      issue 328
- [ ] A root looked at again (§787), what is left: a read that
      never returns, a root offline at launch, files failing one by
      one, and a disk that drops while nothing reads it. The log
      from issue 329 showed none of these (§788)
- [ ] The parts masks kept by a file's content hash alone: a save
      from another app that leaves the hash as it was (the same
      length, a change past the hashed head) finds the old masks,
      as the edit's pictures did before 0.14.0
- [ ] The window's status kept as the root it is for, not as text,
      so two roots of one name do not take each other's words back;
      and the window's own folder pass set aside told as a root's
      is (§788)
- [ ] **Read again**, in a root's menu, asks for a pass over it; a
      slow share said in softer words than "isn't reachable"; a
      second look before a root's tiles are dimmed (issue 231; the
      words are the owner's)
- [ ] The indexer's serve loop holds seven pieces of state for
      passes put by, walks kept, and looks owed: one record a job
      if a fourth lifecycle comes (issue 231's reviews)
- [ ] The ARM64 Linux leg's first run: by hand from master before
      a tag; then a tester's word on a Raspberry Pi 5 (Vulkan on
      v3dv, its largest texture, the runtime's processor floor);
      a time limit on tentative legs once the expression is linted
      (issue 236)
- [ ] A Heal's or Clone's two pins shown as soon as it is made, not
      only once it is chosen in the list; and the source set by a
      second click after the repair is placed, as a tester asked
      (issue 233)
- [ ] The pick, reject, and unflag keys rebindable in Settings >
      Keys, their Shift forms following (discussion 59, 2026-11-28)
- [ ] Other long jobs shown where a running export's card is
      (issue 242)
- [ ] An export's History record matched by the state's id, not by
      the edit as shown: a frame turned after it was queued gets no
      record today (history-step-back's reviews)
- [ ] A relight: directional light placed over the Depth mask's map
      (pixls 61420, 2026-11-28)
- [ ] The Sony ILX-LR1 opened: not in rawler's camera table, the
      sensor the a7R V's; upstream (issue 230, 2026-11-28)
- [ ] Point color, as Lightroom's Color Mixer has it: a color picked
      from the picture with a dropper, then its hue, saturation, and
      luminance shifted, with the range it reaches set on each of the
      three (how wide a hue, how saturated, how bright) and shown as
      a mask while it is set; several points on one frame. Finer
      than the mixer's eight bands: one skin tone or one sky without
      its neighbors. A color-range mask does the picking already
      (the owner, 2026-11-29)
- [ ] A color harmonizer: hues pulled toward a chosen harmony, as
      darktable's (discussion 147, 2026-11-28)
- [ ] The guide as a PDF with each release (discussion 59,
      2026-11-28)
- [ ] Hasselblad beyond the X2D 100C: FFF is not listed, since
      rawler picks its decompressor by the body and not the file, and
      a Flextight scan is an FFF too; the X2D II 100C and 907X are
      listed and refused as unknown cameras; no XCD lens is in
      lensfun. Upstream, with a sample of each (issue 222)
- [ ] One camera, one name: a Sony's JPEG says SONY and its raw Sony,
      so the Camera chip lists the body twice; a camera JPEG's make
      and model through the same table as a raw's (issue 225,
      2026-11-28)
- [ ] The filter bar's chip row says that it scrolls: with many
      cameras and lenses it runs past the right edge and nothing shows
      there is more (the wheel, a drag, or Shift and the wheel move it,
      §168). An edge fade or a thin scroll bar, and a sentence in the
      guide (issue 155)
- [ ] The Library's roots in name order, or an order to choose: they
      stand in the order added, which reads as disorder to someone
      who added each shoot as its own root (issue 154, discussion
      59)
- [ ] `.greycard` off the name of an export written beside its raw
      (issue 116, 2026-11-10). Today the tag is also what keeps
      `IMG_0001.jpg` from being paired with `IMG_0001.CR3` as the
      camera's JPEG, and from writing over the camera's own under
      Overwrite; it goes once an export is told from a camera's file
      by its metadata, and not behind a switch before then
- [ ] The strip's and the panes' show and hide buttons hidden until
      the pointer nears them, as a preference (discussion 89,
      2026-11-10)
- [ ] The state of every section as the default for new edits: each
      switch and option (the display curve among them), not the
      sliders, set from the open frame; the lens setting (§613) is the
      first of these (discussion 89, 2026-11-10)
- [ ] Lossy WebP as an export format: the `image` crate's encoder is
      lossless only, so lossy wants libwebp (BSD, a C build) or a
      pure-Rust encoder found; lossless is in (§632; issue 121,
      2026-11-10)
- [ ] Dehaze on luminance alone, or a blend between that and the
      color one, so the haze's blue shift is dialed in (discussion 59,
      2026-11-10)
- [ ] The canvas as any grey, a slider beside the five swatches, and
      the width of F's mat a setting (discussion 59, 2026-11-10)
- [ ] White balance presets from the camera's own, where a maker
      note carries them (Canon, Nikon), under the fixed six (§636)
- [ ] A saved filter switched on and off from the left pane for
      whatever is open, without the filter bar showing; today a smart
      collection opens the place it was saved from. Covers "raws
      only" (discussion 59, 2026-11-15)
- [ ] Collection sets that fold and unfold under COLLECTIONS: today a
      slash in a name only sorts and mutes the set's name, and a big
      catalog import brings hundreds (discussion 59, 2026-11-23)
- [ ] A stitch for a sheet copied in parts: the film shifted under a
      fixed camera wants a flat, shift-only fit and no projection
      (discussion 59, 2026-11-23)
- [ ] A panorama's alignment adjusted by hand where the fit is
      slightly off (discussion 59, 2026-11-23)
- [ ] A Print module, asked for often: a page with its paper size
      and margins, one picture or a grid of them (a contact sheet)
      with cells and gutters, each fitted or filled; the printer's ICC
      profile and rendering intent, with a soft proof of the result on
      screen and its out-of-gamut colors marked; sharpening for the
      print's size and paper; saved layouts; sent to the system's
      print dialog, or written as a PDF or a JPEG at the printer's
      resolution for a lab (discussion 59, 2026-11-23, and since)
- [ ] A large generative fill beside film grain: scaled into the
      1024 window and back, it comes out softer than the scan around
      it (discussion 59, 2026-11-23)
- [ ] A pair of other kinds as one frame, as a raw and its JPEG are:
      a scanner's TIFF and JPEG of one name (pixls, 2026-11-24)
- [ ] A saturation that darkens a color as it deepens it, as
      darktable's does, beside ours, which moves chroma alone; it
      wants a name (pixls, 2026-11-24)
- [ ] A favorite: a shortcut in the left pane to a folder inside a
      root, where adding it as a root is refused (discussion 59,
      2026-11-15)
- [ ] A color label as its dot alone in the grid, without the cell's
      tint, by a setting (discussion 59, 2026-11-15)
- [ ] The left pane's actions told from its rows: "+ Add a root..."
      and "+ New collection..." read as rows; weight where it helps
      (discussion 59, 2026-11-15)
- [ ] One touch area for a header's reorder drag: the Export queue's
      header carries a copy of `Section`'s (§699)
- [ ] The filter bar folded or closed from the grid itself: today
      only Settings turns it off (2026-11-15)
- [ ] Calibration as Lightroom's: a hue and a saturation for each of
      the camera's primaries and a shadow tint, before the develop's
      color work, beside the camera profile (issue 131, 2026-11-11)
- [ ] The search field kept when the filter bar is off, by a setting
      of its own (issue 123, 2026-11-11)
- [ ] Stars, flag, and label set by the mouse on the picture's own
      marks: five outline stars when none is set, a click to rate and
      the same click to clear, and beside them pick and reject as
      buttons, for whoever does not use the keys; in the grid too
      (issue 123, 2026-11-12)
- [ ] A tooltip with the whole label where a slider's or a switch's
      label is cut short (issue 127; §642: three French labels are cut
      at the default panel width); the labels' one width, with a cap,
      landed in §672
- [ ] A preset previewed while the pointer rests on its row, as a
      look is (§327); a preset needs a develop where a look swaps a
      table (issue 419)
- [ ] A mark on the presets the edit now matches, every section a
      preset carries equal to the frame's, so several may show
      (issue 424); and a key for Reset to Original (issue 423)
- [ ] The `.gcp` preset format written down in the guide: it is
      plain JSON, and nothing says so (issue 420)
- [ ] Presets given more room on the left: a tab of its own or a
      list dragged taller, judged after the left pane's rework (issue
      133, 2026-11-12)
- [ ] Find a lens ranks a body's native mount ahead of adapted ones
      (RF before EF on an RF body), which waits on the mount carried
      in the picker's options (§795)
- [ ] A part's "pick a person" ask surviving into a new mask: making
      a mask clears the tool in hand but not the ask (found reviewing
      issue 363)
- [ ] The lens picker's list held back while its popup is open, which
      waits on Slint's ComboBox saying so; and "made under" hashing
      the profile folder's subfolders (§725)
- [ ] The clipping warning under focus peaking reads the picture
      before the output sharpen (§663)
- [ ] Choose a color grading wheel without enlarging it or moving
      its point: the name chooses, the icon beside it enlarges
      (discussion 166)
- [ ] Clear history, what is left (§760): on every selected frame;
      and a copy that synced between a clear and its Undo keeps the
      steps cleared (discussion 167)
- [ ] Detail by scale, as RawTherapee's Wavelet Levels and ART's
      Local Contrast curve have it: contrast per detail size past
      Texture, Clarity, and Structure's three fixed bands
      (discussions 45 and 161)
- [ ] Past 1:1 a block straddling a turned or perspective source's
      edge shows part canvas and part the clamped edge color, where
      the export has nothing (found reviewing issue 180)
- [ ] A look named by its file, not the .cube's TITLE (pixls,
      2026-11-18; issue 224)
- [ ] The walk of the looks folder off the window's thread: it runs
      at each open of LOOK (§790)
- [ ] A looks folder holding a `Fitted` of the user's own, on a file
      system that ignores case (Windows, macOS): the shared folder
      check compares names by case, so every fit is refused with
      "permission denied" (found reviewing §793). The check should
      compare as the file system does
- [ ] A relative sync: the change, not the value, applied across the
      selected frames (issue 106)
- [ ] Canon headroom (§716) on more bodies and ISOs: the 850D at ISO
      100 holds 0.45 stops and waits on a bracket to show that band
      linear; any other CR3 body needs a frame blown in every channel
      a shutter and ISO
- [ ] What §777 left of the rawler pin: a 12-bit NX1 SRW takes the
      14-bit white and opens two stops dark (upstream has the 12-bit
      mode for the NX500 alone; no sample); a Fujifilm Super CCD raw
      is refused, its staggered layout not handled; tungsten frames
      on the bodies with new matrices unmeasured
- [ ] Light above the declared white on other makers, small and
      unproven (survey, 2026-11-20): Sony A7R V 0.10 stops at ISO 640,
      Nikon Z6III 0.05 (lossy HE frames only), OM-5 0.04; each waits
      on a bracket. The GFX 100S II's green and blue clip 0.002 to
      0.011 stops under its white (the format's maximum, rawler has no
      entry): the clip flag still catches them, by 0.27% at the
      closest; a measured white upstream would make the margin honest
- [ ] A camera match's registration, what §783 left: a scale outside
      the search (a copy cropped 12% passes on a third of frames; a
      panorama's frames register 1% off), which a wider scale range
      would cure; no pair rejected by the fit itself; the
      point-sampled resize in the search aliases a 40 MP JPEG
- [ ] Ricoh GR in camera match: the Image Control read from the
      DNG's maker note; waits on the reporter's DNG and JPEG pairs
      (issue 377)
- [ ] Leica in camera match, the rest: other bodies than the M11
      (an M11-P, M11-D, SL3, or Q3 frame in two styles would say
      whether their notes read the same), and a film style's Contrast
      and Saturation, which the file gives only as lower or higher:
      Saturation scaled chroma by about 13% a step and Contrast was an
      S-curve on one scene, so both could ride on one fitted look
      (§774)
- [ ] DNG previews, what is left: JPEG XL, tiled, and 9 to 16 bit
      previews are passed over for the next one; a preview is read
      with the whole file in memory (65 MB at 60 MP), where the IFD
      and its strip would do; upstream, rawler's `preview_image`
      takes the first preview listed, and a public
      `apply_linearization` would spare consumers the table
- [ ] A clearer name for the Lens section's From the file, which
      reads as the raw's own corrections (issue 189). The owner's
      wording
- [ ] A generative fill's patch holds only sRGB's colors: its window
      is clamped into sRGB on the way to the model and comes back so,
      feather included, where the picture around it keeps the working
      space's (audit, 2026-11-20; discussion 193 asked about gamut)
- [ ] The lens match (§723), what is left: a lens name with no line
      word on a body of another line; Sigma's and Tamron's own line
      words; the database's 36 bare-number names

## Blocked

Work that waits on someone outside the repo: a protocol reaching
Slint, a runtime exposing what it knows, a rawler release. It joins a
release when the wait clears.

#### Platform
- [ ] SignPath's padded version check changed for a version that is
      not six characters long (1.0.0), in `packaging/signpath` and in
      SignPath's copies (§732)
- [ ] The first release under SignPath Foundation's certificate
      (§732), which waits on its issue; the allowed branch names
      tightened once a tag's request shows its ref. 0.13.0 went out
      unsigned, the repository variable `WINDOWS_SIGNING` off: delete
      it, and give that release the changelog's line
- [ ] A GPU path for the models on Windows on ARM: pyke publishes an
      ARM64 Windows build of ONNX Runtime with DirectML, no WebGPU,
      and DirectML ships with Windows, so ort-dylib could make our
      library from that archive and the models would leave the CPU
      there. Waits on a tester running the aarch64-windows package
      at all (§372), then on reading what the DirectML provider
      needs beside the library

- [ ] The window's own monitor for the profile, without choosing it.
      Waits on the Wayland color-management protocol reaching Slint's
      winit backend (§17)
- [ ] HDR output. The same wait; check each Slint release (§5, §17)
- [ ] Wide-gamut output: a profile away once the compositor says which
      monitor (§17)
- [ ] Self-update from the editor: when the check (§186) finds a newer
      release, an opt-in Update button on the Settings sheet downloads
      the platform's package, verifies it against the release's
      SHA256SUMS (§657), installs it where the running copy was put
      (rename and relaunch on Windows, the bundle and its quarantine
      flag on the Mac, the tarball's folder or the AppImage on Linux),
      relaunches, and rolls back if the new copy does not start; the
      release page stays a click away. Waits on a signed build on
      Windows (Authenticode; the Mac is notarized, §440) so a swapped
      binary is not refused; §186's reasons against it stand until then

#### Upstream

- [ ] Slint's plugin for coding assistants tried once it ships in a
      release (slint-ui/ai-plugins, announced 2026-11-30, its docs
      still unreleased): a skill for `.slint`, and a server inside
      the running window that reports the accessibility tree and
      takes input, which our snapshot and key runs cannot. Waits on
      the Slint version it needs; the server behind a cargo feature,
      off in a release, and only ever on a private session bus
- [ ] A merged DNG's embedded preview past 1024 px: rawler's
      `DngWriter::preview` shrinks anything wider to fit 1024x768, by
      nearest neighbor; wants a size in dnglab's writer, then a pin
      bump (`merge::PREVIEW_SIDE`)
- [ ] Drop the rawler `[patch.crates-io]`. Waits on a rawler release
      carrying dnglab/dnglab#896 (the Deflate float writer) and #835
      (Nikon HE); the pin is the fork's float-deflate-pin, upstream
      main plus those (§524)
- [ ] rawler's DNG decoder reads the image data on a dummy read, so a
      DNG's `Stance` costs a decode; report and fix upstream, then
      drop the tag reader in `dng_mosaic` (§322)
- [ ] rawler's TIFF reader follows the next-IFD pointer with no cycle
      check when given no chain limit, so a file whose IFD0 points at
      itself grows memory until killed; its CR3 path parses the CMT
      boxes that way (§180). Report upstream with the 26-byte
      reproducer in `decode/style.rs`'s test; a visited set and a
      default chain limit is the fix
- [ ] rawler 0.8 on a CR3 with a zero-size box in `moov` loops
      until it runs out of memory, and its RW2 decoder divides by
      zero on a zero height (§160). Filed as dnglab/dnglab#848 and
      #850; the first is fixed on main by #855 (2026-10-17), in our
      pin since the same day, the second is open. The zeroed CTMD
      record of #849 is
      fixed by our #851; the NEF, RAF and RW2 panics on a zeroed tail
      are dnglab/dnglab#852, open, and the survey's guard (§324)
      catches them meanwhile
- [ ] rawler on a CR3 whose box carries a 64-bit size that wraps the
      offset past it asks for 6 GiB and aborts, on the whole file as on
      the ends (§324). #855 rejects a zero or undersized box but not a
      size that overflows the offset; report upstream as its follow-up
- [ ] ort rc.13 ignores every `ep::WebGPU` option (the key prefix is
      applied twice); greycard sets them through a config entry
      instead (§159). Fixed in ort rc.14; rc.15 builds and passes
      on our ONNX Runtime 1.28 with `api-27` kept (trial on the
      branch `worktree-agent-af1fe58eca13b72c8`, 2026-11-18), needs
      one unsafe call to keep mapped weights off the heap, and has
      no exit hook, though §714's ending stays; move when we want
      the options or ONNX Runtime 1.31, alone, after a close after a
      denoise on Windows
- [ ] The GPU Subject model on Windows adapters: its remaining
      Splits need nine storage buffers; an adapter allowing fewer
      falls back to the CPU. Runs on WebGPU on an M5 Mac
      (2026-10-24); check Windows (§159)
- [ ] The camera's own vignetting correction is about half of
      lensfun's on the R6 II with the RF 50mm f/1.2: measured against
      the embedded JPEG by the camera match trial
      (`docs/camera-match.md`). Decide whether the profile, a
      strength, or the maker's own table is the answer; ties to the
      next line
- [ ] The makers' embedded lens corrections, exact where a file carries
      them. Waits on rawler surfacing them (and the Panasonic lens name)
      (discussion 187)
- [ ] rawler reads a Pentax DNG's lens from its maker note; our own
      read (§737) goes when it does. The patch is written; waits on
      the pull request
- [ ] lensfun lacks the smc PENTAX-FA 35mm F2 AL, so a K-1 with it
      finds its body and no profile (issue 197)
- [ ] lensfun calibrates the Sigma 50mm f/1.4 DG HSM Art with a
      distortion k1 of exactly zero (made on a Canon 6D), so it gets no
      distortion correction where Adobe's profile straightens it; measure
      it and contribute the entry to lensfun (§142)
- [ ] rawler's lens database lacks the Sigma 28mm F1.4 DG HSM Art on
      the Canon mounts and the Sony FE 24-70mm F2.8 GM II, and finds
      two definitions for one Canon ID; each decode of such a file
      warns and asks for an upstream issue. Contribute the entries
      to rawler; until then those warnings are kept out of the log
- [ ] rawler's TIFF reader sizes a value by its count before reading
      it: one flipped count in a CR3's maker note asked for 28 GB, so a
      corrupt or crafted raw can take the decode down. Wants raising
      upstream with a bound against the file's length (found fuzzing
      the Canon mode reader, 2026-11-17)
- [ ] ONNX Runtime's WebGPU Conv is wrong for input channel counts
      that are a multiple of 3 but not 12 (§399); report upstream with
      the reproducer under target/rorem/ortbug
- [ ] Blender's sRGB and P3 guard rail lerps the luminance toward the
      opponent-compensated one by its 0.08 power; that step is Eary
      Chow's and his generator carries no license, so the port ships
      darktable's form of the rail, which departs from Blender's sRGB
      table by a 99th percentile of 18 levels on saturated colors
      inside Rec.2020 (§231). Waits on a license from its author, or on
      a derivation of our own from the method
