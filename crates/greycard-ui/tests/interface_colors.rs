//! The interface's re-encoding in the renderer the window ships with,
//! femtovg on wgpu, our vendored copy: what a Mac sets for a window
//! tagged with the monitor's space (`layer_space`). Drawn off any
//! window, on a platform of the test's own whose window adapter
//! renders to a texture we read back.
//!
//! Fills, a cached layer, gradients, shadows, text, and pixel buffers,
//! straight and premultiplied, come out re-encoded, a native texture
//! (how the picture comes) as it went in, and with no re-encoding set,
//! as everywhere but a Mac, everything as it went in. Set as the editor
//! sets it, at the renderer's setup, the first frame's background is
//! re-encoded too, and set between frames, as a change of the MONITOR
//! choice does, the next frame is all the new one's.
//!
//! A color emoji is not covered: femtovg rasterizes a color bitmap
//! glyph into its own atlas, past the renderer, so it is drawn as sRGB
//! values and read through the window's tag (the editor's own words
//! have none).

use std::cell::Cell;
use std::rc::{Rc, Weak};

use greycard_gpu::wgpu as gpu;
use greycard_viewport::display::{MonitorProfile, Reencode};
use slint::platform::femtovg_renderer::FemtoVGWGPURenderer;
use slint::platform::{Platform, PlatformError, Renderer, WindowAdapter};
use slint::{ComponentHandle, PhysicalSize};

// No edition, as the editor's own build sets none.
#[allow(deprecated)]
mod swatches_ui {
    slint::slint! {
        export component Swatches inherits Window {
            in property <image> buffer;
            in property <image> native;
            in property <image> half;
            background: #1a1a1a;
            // #6ea8ff and #e0645c, which Rust's tokens cannot hold.
            Rectangle {
                x: 0; y: 0; width: 64px; height: 64px;
                cache-rendering-hint: true;
                Rectangle { background: rgb(110, 168, 255); }
            }
            Rectangle { x: 64px; y: 0; width: 64px; height: 64px; background: rgb(110, 168, 255); }
            Rectangle { x: 128px; y: 0; width: 64px; height: 64px; background: rgb(224, 100, 92); }
            Image { x: 0; y: 64px; width: 64px; height: 64px; source: root.buffer; }
            Image { x: 64px; y: 64px; width: 64px; height: 64px; source: root.native; }
            Image { x: 128px; y: 64px; width: 64px; height: 64px; source: root.half; }
            Rectangle {
                x: 192px; y: 64px; width: 64px; height: 64px;
                background: @linear-gradient(90deg, rgb(224, 100, 92) 0%, rgb(110, 168, 255) 100%);
            }
            // The shadow falls on the cell's right half.
            Rectangle {
                x: 0; y: 128px; width: 32px; height: 64px;
                background: #1a1a1a;
                drop-shadow-color: rgb(110, 168, 255);
                drop-shadow-offset-x: 32px;
                drop-shadow-blur: 4px;
            }
            Text {
                x: 64px; y: 128px; width: 64px; height: 64px;
                text: "I";
                font-size: 56px;
                font-weight: 900;
                horizontal-alignment: center;
                vertical-alignment: center;
                color: rgb(110, 168, 255);
            }
        }
    }
}
use swatches_ui::Swatches;

struct Adapter {
    window: slint::Window,
    renderer: FemtoVGWGPURenderer,
    size: Cell<PhysicalSize>,
}

impl WindowAdapter for Adapter {
    fn window(&self) -> &slint::Window {
        &self.window
    }
    fn size(&self) -> PhysicalSize {
        self.size.get()
    }
    fn renderer(&self) -> &dyn Renderer {
        &self.renderer
    }
}

struct Headless(Rc<Adapter>);

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }
}

// A row of the read back a multiple of wgpu's 256 bytes.
const W: u32 = 256;
const H: u32 = 192;

fn render(adapter: &Adapter, device: &gpu::Device, queue: &gpu::Queue) -> Vec<u8> {
    let texture = device.create_texture(&gpu::TextureDescriptor {
        label: Some("swatches"),
        size: gpu::Extent3d {
            width: W,
            height: H,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: gpu::TextureDimension::D2,
        format: gpu::TextureFormat::Rgba8Unorm,
        usage: gpu::TextureUsages::RENDER_ATTACHMENT | gpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    adapter
        .renderer
        .render_to_texture(&texture)
        .expect("rendering the swatches");
    let row = W * 4;
    let buffer = device.create_buffer(&gpu::BufferDescriptor {
        label: Some("swatches read back"),
        size: u64::from(row * H),
        usage: gpu::BufferUsages::COPY_DST | gpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        gpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: gpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(H),
            },
        },
        gpu::Extent3d {
            width: W,
            height: H,
            depth_or_array_layers: 1,
        },
    );
    queue.submit(Some(encoder.finish()));
    let slice = buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(gpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    device
        .poll(gpu::PollType::wait_indefinitely())
        .expect("waiting for the read back");
    rx.recv()
        .expect("map callback")
        .expect("mapping the read back");
    slice
        .get_mapped_range()
        .expect("reading the read back")
        .to_vec()
}

fn at(frame: &[u8], x: u32, y: u32) -> [u8; 3] {
    let i = ((y * W + x) * 4) as usize;
    [frame[i], frame[i + 1], frame[i + 2]]
}

/// The pixel at the middle of the 64 px swatch at `(column, row)`.
fn swatch(frame: &[u8], column: u32, row: u32) -> [u8; 3] {
    at(frame, column * 64 + 32, row * 64 + 32)
}

/// The text cell's pixel furthest from `background`: inside the
/// glyph's stem, wholly covered.
fn glyph(frame: &[u8], background: [u8; 3]) -> [u8; 3] {
    let far = |c: [u8; 3]| {
        (0..3)
            .map(|k| i32::from(c[k]).abs_diff(i32::from(background[k])))
            .sum::<u32>()
    };
    (64..128)
        .flat_map(|x| (128..192).map(move |y| (x, y)))
        .map(|(x, y)| at(frame, x, y))
        .max_by_key(|&c| far(c))
        .expect("a cell")
}

const GREY: [u8; 3] = [0x1a; 3];
const ACCENT: [u8; 3] = [0x6e, 0xa8, 0xff];
const RED: [u8; 3] = [0xe0, 0x64, 0x5c];

/// The window's background, the cached layer, the two fills, the
/// buffer, the native texture, the shadow, and the text, as read back.
fn swatches(frame: &[u8]) -> [[u8; 3]; 8] {
    let background = swatch(frame, 3, 0);
    [
        background,
        swatch(frame, 0, 0),
        swatch(frame, 1, 0),
        swatch(frame, 2, 0),
        swatch(frame, 0, 1),
        swatch(frame, 1, 1),
        at(frame, 48, 160),
        glyph(frame, background),
    ]
}

/// What each of `swatches` should be, through `to` where one is set.
fn wanted(to: Option<&Reencode>) -> [[u8; 3]; 8] {
    let re = |c: [u8; 3]| re(to, c);
    [
        re(GREY),
        re(ACCENT),
        re(ACCENT),
        re(RED),
        re(GREY),
        GREY,
        re(ACCENT),
        re(ACCENT),
    ]
}

fn re(to: Option<&Reencode>, c: [u8; 3]) -> [u8; 3] {
    let mut px = c;
    if let Some(to) = to {
        to.straight(&mut px, 3);
    }
    px
}

/// The half-covered premultiplied accent over the background and the
/// gradient's middle, worked in the encoding drawn in (the tag's where
/// one is set), each within the roundings on the way.
fn blends(frame: &[u8], to: Option<&Reencode>) {
    let mix = |a: [u8; 3], b: [u8; 3], t: f32| {
        [0, 1, 2].map(|k| f32::from(a[k]) * (1.0 - t) + f32::from(b[k]) * t)
    };
    let near = |what: &str, got: [u8; 3], want: [f32; 3]| {
        for k in 0..3 {
            assert!(
                (f32::from(got[k]) - want[k]).abs() <= 2.0,
                "{what}: {got:?} for {want:?}"
            );
        }
    };
    let alpha = f32::from(HALF) / 255.0;
    near(
        "the premultiplied buffer",
        swatch(frame, 2, 1),
        mix(re(to, GREY), re(to, ACCENT), alpha),
    );
    near(
        "the gradient's middle",
        swatch(frame, 3, 1),
        mix(re(to, RED), re(to, ACCENT), 32.5 / 64.0),
    );
}

const HALF: u8 = 128;

/// The re-encoding as the renderer takes it, as the editor hands it.
struct Interface(Rc<Reencode>);

impl i_slint_renderer_femtovg::Reencoder for Interface {
    fn straight(&self, px: &mut [u8], bytes_per_pixel: usize) {
        self.0.straight(px, bytes_per_pixel);
    }

    fn premultiplied(&self, px: &mut [u8]) {
        self.0.premultiplied(px);
    }
}

fn set(to: Option<&Rc<Reencode>>) {
    i_slint_renderer_femtovg::set_interface_colors(to.map(|to| {
        let reencode: i_slint_renderer_femtovg::Reencode = Rc::new(Interface(to.clone()));
        reencode
    }));
}

fn reencode(monitor: MonitorProfile) -> Rc<Reencode> {
    Rc::new(
        Reencode::srgb_to(&monitor)
            .expect("the re-encoding")
            .expect("not sRGB"),
    )
}

#[test]
fn all_but_a_native_texture_is_re_encoded_from_the_first_frame() {
    let Some((device, queue)) = greycard_viewport::testing::device("interface_colors") else {
        return;
    };
    let instance = greycard_gpu::instance();
    let adapter = Rc::new_cyclic(|weak: &Weak<Adapter>| Adapter {
        window: slint::Window::new(weak.clone() as Weak<dyn WindowAdapter>),
        renderer: FemtoVGWGPURenderer::new(instance, device.clone(), queue.clone())
            .expect("a femtovg renderer"),
        size: Cell::new(PhysicalSize::new(W, H)),
    });
    slint::platform::set_platform(Box::new(Headless(adapter.clone()))).expect("our platform");
    let ui = Swatches::new().expect("the swatches");
    let mut grey = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(64, 64);
    for p in grey.make_mut_slice() {
        *p = slint::Rgb8Pixel {
            r: GREY[0],
            g: GREY[1],
            b: GREY[2],
        };
    }
    ui.set_buffer(slint::Image::from_rgb8(grey));
    let native = {
        use gpu::util::DeviceExt;
        let texels: Vec<u8> = (0..64 * 64)
            .flat_map(|_| [GREY[0], GREY[1], GREY[2], 255])
            .collect();
        device.create_texture_with_data(
            &queue,
            &gpu::TextureDescriptor {
                label: Some("native"),
                size: gpu::Extent3d {
                    width: 64,
                    height: 64,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: gpu::TextureDimension::D2,
                format: gpu::TextureFormat::Rgba8Unorm,
                // Slint imports only a texture it could draw into.
                usage: gpu::TextureUsages::TEXTURE_BINDING
                    | gpu::TextureUsages::RENDER_ATTACHMENT
                    | gpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
            gpu::util::TextureDataOrder::LayerMajor,
            &texels,
        )
    };
    ui.set_native(slint::Image::try_from(native).expect("the texture imports"));
    let mut half = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(64, 64);
    let times = |c: u8| ((u32::from(c) * u32::from(HALF) + 127) / 255) as u8;
    for p in half.make_mut_slice() {
        *p = slint::Rgba8Pixel {
            r: times(ACCENT[0]),
            g: times(ACCENT[1]),
            b: times(ACCENT[2]),
            a: HALF,
        };
    }
    ui.set_half(slint::Image::from_rgba8_premultiplied(half));

    // Adobe RGB's, the one whose curve is not sRGB's, set as the editor
    // sets it: at the renderer's setup, before the first frame.
    let adobe = reencode(MonitorProfile::AdobeRgb);
    let at_setup = adobe.clone();
    ui.window()
        .set_rendering_notifier(move |state, _| {
            if matches!(state, slint::RenderingState::RenderingSetup) {
                set(Some(&at_setup));
            }
        })
        .expect("a notifier");
    ui.show().expect("showing the swatches");
    let want = wanted(Some(&adobe));
    assert_ne!(want[0], GREY, "Adobe RGB moves the grey");
    let first = render(&adapter, &device, &queue);
    assert_eq!(
        swatches(&first),
        want,
        "the first frame: all but the native texture re-encoded"
    );
    blends(&first, Some(&adobe));

    // P3's, set between frames as a change of the choice does: the next
    // frame is all P3's, the cached layer and the clear too.
    let p3 = reencode(MonitorProfile::DisplayP3);
    set(Some(&p3));
    let next = render(&adapter, &device, &queue);
    assert_eq!(
        swatches(&next),
        wanted(Some(&p3)),
        "the frame after the change"
    );
    blends(&next, Some(&p3));

    // Taken off, as everywhere but a Mac, everything as it went in.
    set(None);
    let plain = render(&adapter, &device, &queue);
    assert_eq!(swatches(&plain), wanted(None));
    blends(&plain, None);
}
