//! Every render corpus tree as Direct2D draws it (spec §17, renderer parity), against the PNGs in
//! `tests/snapshots/windows-<build>/`, one set per Windows build, since each draws text a little
//! differently (as ADR 0015's per-macOS sets). Drawn the same on every machine: on WARP (the
//! software rasterizer), at 1×, in a fixed box per slot (the expanded slot's 320 × 120 pt, the
//! compact slots' 84 × 32), on the notch's black, in English (`en-US`) at a fixed time.
//!
//! Re-record with `SNAPSHOT_TESTING_RECORD=all` and review the images. Without it a missing or
//! different image fails, and what was drawn goes to `$SNAPSHOT_ARTIFACTS/windows/`, which CI
//! uploads as `windows-snapshots`. A build with no reference set at all only warns and writes
//! its images there: references can be recorded only on a Windows runner, so the first run of a
//! new build is how its set is made (download, review, commit), and the required check must not
//! wait on it.
#![cfg(all(windows, not(loom)))]

use std::path::{Path, PathBuf};
use std::{env, fs};

use notcho_hostkit::arrange::{Arranger, Size};
use notcho_hostkit::geometry::Rect;
use notcho_hostkit::layout::{Cross, Placement};
use notcho_hostkit::paint::Painter;
use notcho_hostkit::render::{RenderNode, right_to_left};
use notcho_protocol::tree::{Mode, Slot, validate};
use notcho_windows::direct2d::{Canvas, Measurer};
use notcho_windows::format::Icu;
use serde_json::Value;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_CPU_READ, D2D1_BITMAP_OPTIONS_TARGET,
    D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_MAP_OPTIONS_READ, D2D1CreateFactory, ID2D1DeviceContext, ID2D1Factory1,
};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::core::Interface;
use windows_numerics::Matrix3x2;
use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};

/// 12:34:56 UTC on 1 January 1970, as the Mac's snapshots.
const NOW: f64 = 45_296.0;

/// The Windows build that drew the images, as `windows-26100`.
fn build() -> String {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (key, value) = (
        wide(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"),
        wide("CurrentBuildNumber"),
    );
    let mut buffer = [0u16; 32];
    let mut size = (buffer.len() * 2) as u32;
    // SAFETY: the names are NUL-terminated; the buffer holds `size` bytes.
    let read = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    assert_eq!(read, 0, "the Windows build can't be read");
    let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    format!("windows-{}", String::from_utf16_lossy(&buffer[..len]))
}

/// `tree` drawn in `slot`'s box, as rows of RGB pixels.
fn draw(
    canvas: &Canvas,
    dc: &ID2D1DeviceContext,
    tree: &RenderNode,
    slot: Slot,
    locale: Option<&str>,
) -> (u32, u32, Vec<u8>) {
    let (width, height) = if slot == Slot::Expanded {
        (320, 120)
    } else {
        (84, 32)
    };
    let formatter = Icu::new("en-US");
    let none = |_: &str| None::<Size>;
    let measure = Measurer {
        canvas,
        images: &none,
    };
    let rtl = right_to_left(locale);
    let area = Rect::new(0.0, 0.0, f64::from(width), f64::from(height));
    let placement = Placement::new(if rtl { Cross::End } else { Cross::Start }, Cross::Start);
    let arranged = Arranger::new(&measure, &formatter, NOW).arrange(tree, area, placement, rtl);
    let painting = Painter {
        measure: &measure,
        formatter: &formatter,
        now: NOW,
        elapsed: 0.0,
        reduce_motion: false,
        right_to_left: rtl,
    }
    .paint(tree, &arranged);
    let pixel = D2D1_PIXEL_FORMAT {
        format: DXGI_FORMAT_B8G8R8A8_UNORM,
        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
    };
    let size = D2D_SIZE_U { width, height };
    // SAFETY: COM calls on this thread; the mapped rows are read before `Unmap`.
    unsafe {
        let target = dc
            .CreateBitmap(
                size,
                None,
                0,
                &D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: pixel,
                    dpiX: 96.0,
                    dpiY: 96.0,
                    bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
                    ..Default::default()
                },
            )
            .unwrap();
        dc.SetTarget(&target);
        dc.BeginDraw();
        dc.SetTransform(&Matrix3x2::identity());
        dc.Clear(Some(&D2D1_COLOR_F {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 1.0,
        }));
        canvas.draw(dc, &painting.ops, &|_| None).unwrap();
        dc.EndDraw(None, None).unwrap();
        let read = dc
            .CreateBitmap(
                size,
                None,
                0,
                &D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: pixel,
                    dpiX: 96.0,
                    dpiY: 96.0,
                    bitmapOptions: D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                    ..Default::default()
                },
            )
            .unwrap();
        read.CopyFromBitmap(None, &target, None).unwrap();
        let mapped = read.Map(D2D1_MAP_OPTIONS_READ).unwrap();
        let mut rgb = Vec::with_capacity((width * height * 3) as usize);
        for y in 0..height {
            let row = std::slice::from_raw_parts(
                mapped.bits.add((y * mapped.pitch) as usize),
                (width * 4) as usize,
            );
            for p in row.as_chunks::<4>().0 {
                rgb.extend([p[2], p[1], p[0]]);
            }
        }
        read.Unmap().unwrap();
        (width, height, rgb)
    }
}

fn write_png(path: &Path, width: u32, height: u32, rgb: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut encoder = png::Encoder::new(fs::File::create(path).unwrap(), width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .unwrap()
        .write_image_data(rgb)
        .unwrap();
}

/// A PNG's size and RGB pixels.
fn read_png(path: &Path) -> Option<(u32, u32, Vec<u8>)> {
    let mut decoder = png::Decoder::new(std::io::BufReader::new(fs::File::open(path).ok()?));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut buffer = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buffer).ok()?;
    let channels = info.color_type.samples();
    let rgb = buffer[..info.buffer_size()]
        .chunks_exact(channels)
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    Some((info.width, info.height, rgb))
}

/// The share of pixels with a channel more than 16 apart, as the Mac's 98 % perceptual precision
/// allows small anti-aliasing changes; 1 for images of different sizes.
fn differing(a: &(u32, u32, Vec<u8>), b: &(u32, u32, Vec<u8>)) -> f64 {
    if (a.0, a.1) != (b.0, b.1) {
        return 1.0;
    }
    let pixels = a.2.as_chunks::<3>().0.iter().zip(b.2.as_chunks::<3>().0);
    let off = pixels
        .filter(|(p, q)| p.iter().zip(*q).any(|(x, y)| x.abs_diff(*y) > 16))
        .count();
    off as f64 / f64::from(a.0 * a.1)
}

#[test]
fn corpus_trees_draw_as_recorded() {
    // SAFETY: COM calls on this thread.
    let (canvas, dc) = unsafe {
        let mut d3d = None;
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_WARP,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut d3d),
            None,
            None,
        )
        .unwrap();
        let dxgi: IDXGIDevice = d3d.unwrap().cast().unwrap();
        let factory: ID2D1Factory1 =
            D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).unwrap();
        let device = factory.CreateDevice(&dxgi).unwrap();
        let canvas = Canvas::new(&factory, &device).unwrap();
        let dc = device
            .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
            .unwrap();
        (canvas, dc)
    };
    let corpus: Vec<Value> = serde_json::from_str(include_str!(
        "../../../crates/notcho-protocol/tests/fixtures/render-corpus.json"
    ))
    .unwrap();
    let build = build();
    let references = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/snapshots")
        .join(&build);
    let record = env::var("SNAPSHOT_TESTING_RECORD").is_ok_and(|r| r == "all");
    let artifacts =
        env::var_os("SNAPSHOT_ARTIFACTS").map(|d| PathBuf::from(d).join("windows").join(&build));
    let first = !references.exists();
    let mut failures = Vec::new();
    for case in corpus {
        let name = case["name"].as_str().unwrap();
        let slot = *Slot::ALL
            .iter()
            .find(|s| s.name() == case["slot"].as_str().unwrap())
            .unwrap();
        let root = validate(slot, &case["tree"].to_string(), Mode::Production)
            .unwrap()
            .root
            .unwrap();
        let drawn = draw(
            &canvas,
            &dc,
            &RenderNode::new(&root),
            slot,
            case["locale"].as_str(),
        );
        let file = format!("{name}.png");
        if record {
            write_png(&references.join(&file), drawn.0, drawn.1, &drawn.2);
            continue;
        }
        let same = !first
            && read_png(&references.join(&file)).is_some_and(|r| differing(&r, &drawn) <= 0.005);
        if !same {
            if let Some(dir) = &artifacts {
                write_png(&dir.join(&file), drawn.0, drawn.1, &drawn.2);
            }
            failures.push(name.to_owned());
        }
    }
    if first && !record {
        // not localized: CI's log, as a GitHub annotation
        println!(
            "::warning::No Windows render snapshots for {build}: the drawn images are in the windows-snapshots artifact; review them and commit them under hosts/windows/tests/snapshots/{build}/"
        );
        return;
    }
    assert!(
        failures.is_empty(),
        "drawn differently from {}: {failures:?}",
        references.display()
    );
}
