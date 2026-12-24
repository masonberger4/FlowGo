//! Draws made-up scenes and checks the images.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use flowgo_layout::render::{count_axis, smoothed};
use flowgo_layout::{
    AxisScene, Body, LabelScene, LayerScene, Options, PdfWriter, PlotScene, Scene, SceneItem, Shape,
    ShapeScene, TextScene, TickScene, YMode, render_jpeg, render_pdf, render_png, render_svg, text_box_size,
};

fn bump(centre: f64, spread: f64, events: f64) -> Vec<u32> {
    (0..256)
        .map(|bin| {
            let z = (f64::from(bin) - centre) / spread;
            (events * (-0.5 * z * z).exp()) as u32
        })
        .collect()
}

fn axis(title: &str) -> AxisScene {
    AxisScene {
        title: title.to_owned(),
        ticks: (0..=4)
            .map(|k| TickScene {
                at: f64::from(k) / 4.0,
                label: Some(format!("{}K", k * 50)),
            })
            .collect(),
    }
}

fn overlay(x: f64, y: f64, layers: usize, mode: YMode) -> PlotScene {
    let colors = [[59, 111, 212], [212, 59, 59], [46, 158, 91], [224, 138, 30]];
    PlotScene {
        x,
        y,
        width: 200.0,
        height: 160.0,
        x_axis: axis("Marker-A"),
        body: Body::Histograms {
            layers: (0..layers)
                .map(|k| LayerScene {
                    label: format!("Sample {k} / Cells"),
                    color: colors[k % colors.len()],
                    events: 1000 * (k as u64 + 1),
                    counts: bump(60.0 + 40.0 * k as f64, 14.0, 500.0 * (k as f64 + 1.0)),
                })
                .collect(),
            mode,
        },
        legend: true,
        outlines: Vec::new(),
        note: None,
    }
}

fn density(x: f64, y: f64) -> PlotScene {
    let bins = 64usize;
    let mut counts = vec![0u32; bins * bins];
    for row in 0..bins {
        for column in 0..bins {
            let (dx, dy) = (column as f64 - 30.0, row as f64 - 34.0);
            counts[row * bins + column] = (400.0 * (-(dx * dx + dy * dy) / 120.0).exp()) as u32;
        }
    }
    PlotScene {
        x,
        y,
        width: 160.0,
        height: 160.0,
        x_axis: axis("FSC-A"),
        body: Body::Density {
            layer: LayerScene {
                label: "Sample 1".to_owned(),
                color: [59, 111, 212],
                events: 5000,
                counts,
            },
            bins,
            y: axis("SSC-A"),
        },
        legend: false,
        outlines: Vec::new(),
        note: None,
    }
}

fn scene() -> Scene {
    Scene {
        width: 612.0,
        height: 792.0,
        items: vec![
            SceneItem::Text(TextScene {
                x: 72.0,
                y: 40.0,
                text: "Overlay test\nsecond line".to_owned(),
                size: 14.0,
                width: None,
                height: None,
                color: [0, 0, 0],
                border: None,
            }),
            SceneItem::Text(TextScene {
                x: 340.0,
                y: 20.0,
                text: "A text box with a line around it".to_owned(),
                size: 11.0,
                width: Some(220.0),
                height: Some(50.0),
                color: [200, 0, 0],
                border: Some([0, 0, 0]),
            }),
            SceneItem::Plot(overlay(72.0, 90.0, 3, YMode::Modal)),
            SceneItem::Plot(overlay(340.0, 90.0, 4, YMode::Count)),
            SceneItem::Plot(density(72.0, 400.0)),
            SceneItem::Plot(PlotScene {
                note: Some("Add a population to this plot".to_owned()),
                ..overlay(340.0, 400.0, 0, YMode::Modal)
            }),
        ],
    }
}

fn draw(scene: &Scene, dpi: f64, band_bytes: usize) -> (Vec<u8>, flowgo_layout::Rendered) {
    let mut file = Vec::new();
    let done = render_png(scene, Options { dpi, band_bytes }, &mut file).unwrap();
    (file, done)
}

fn decode(file: &[u8]) -> (png::OutputInfo, Vec<u8>) {
    let mut reader = png::Decoder::new(std::io::Cursor::new(file)).read_info().unwrap();
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut pixels).unwrap();
    pixels.truncate(info.buffer_size());
    (info, pixels)
}

#[test]
fn bands_leave_no_seams() {
    let scene = scene();
    let (whole, one) = draw(&scene, 96.0, 64 << 20);
    assert_eq!(one.bands, 1);
    let (_, whole_pixels) = decode(&whole);
    for band_bytes in [1, 40_000, 300_000] {
        let (banded, many) = draw(&scene, 96.0, band_bytes);
        assert!(many.bands > 1);
        assert!(many.band_bytes <= band_bytes.max(9 * 816 * 4));
        let (info, pixels) = decode(&banded);
        assert_eq!((info.width, info.height), (816, 1056));
        let differing = pixels.iter().zip(&whole_pixels).filter(|(a, b)| a != b).count();
        let worst = pixels
            .iter()
            .zip(&whole_pixels)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap();
        // A shape cut by a band's edge may be smoothed a shade differently.
        assert!(
            worst <= 24,
            "bands of {band_bytes} bytes: a pixel is off by {worst}"
        );
        assert!(
            differing * 1000 < pixels.len(),
            "bands of {band_bytes} bytes: {differing} values differ"
        );
    }
}

#[test]
fn the_page_is_white_with_ink_where_the_plots_are() {
    let scene = scene();
    let (file, done) = draw(&scene, 72.0, 8 << 20);
    assert_eq!((done.width, done.height), (612, 792));
    let (_, pixels) = decode(&file);
    let at = |x: usize, y: usize| &pixels[(y * 612 + x) * 3..(y * 612 + x) * 3 + 3];
    assert_eq!(at(5, 5), [255, 255, 255]);
    assert_eq!(at(600, 780), [255, 255, 255]);
    // The left edge of the first plot's box is dark.
    assert!(at(72, 170).iter().all(|channel| *channel < 200));
    // Under the first layer's peak the fill is tinted blue.
    let inside = at(72 + 47, 90 + 150);
    assert!(inside[2] > inside[0] && inside != [255, 255, 255]);
    // The centre of the density plot is hot (red over blue).
    let hot = at(72 + 76, 400 + 160 - 86);
    assert!(hot[0] > 150 && hot[2] < 120, "{hot:?}");
}

/// The rows of a 72 dpi page, from `top` to `bottom`, that hold ink between
/// `left` and `right`, and whether any of that ink is not grey.
fn inked_rows(scene: &Scene, [left, top, right, bottom]: [usize; 4]) -> (Vec<usize>, bool) {
    let (file, _) = draw(scene, 72.0, 64 << 20);
    let (info, pixels) = decode(&file);
    let width = info.width as usize;
    let mut coloured = false;
    let rows = (top..bottom)
        .filter(|row| {
            let mut ink = false;
            for column in left..right {
                let pixel = &pixels[(row * width + column) * 3..][..3];
                ink |= pixel.iter().any(|part| *part < 200);
                coloured |= pixel[0] > pixel[1].saturating_add(60);
            }
            ink
        })
        .collect();
    (rows, coloured)
}

#[test]
fn a_text_is_drawn_in_its_box_as_flowjo_draws_one() {
    // The sizes FlowJo drew for boxes FlowGo wrote: two lines of 11
    // points need 138 points across, and one line of 12 points 33 down.
    // FlowJo's letters are whole points wide, so its lines come out a
    // point or two longer than these.
    let [width, height] = text_box_size(
        "FlowJo's box, moved\nand reworded in FlowGo",
        11.0,
        Some(135.0),
        Some(60.0),
    );
    assert!((135.5..139.0).contains(&width), "{width}");
    assert_eq!(height, 60.0);
    let [width, height] = text_box_size("A line of text made in FlowGo", 12.0, Some(183.0), Some(25.0));
    assert_eq!(width, 183.0);
    assert!((32.5..33.5).contains(&height), "{height}");
    let [width, _] = text_box_size(
        "A text box made in FlowGo whose words wrap inside the box",
        14.0,
        Some(135.0),
        None,
    );
    assert!((392.0..396.0).contains(&width), "{width}");
    assert_eq!(text_box_size("", 10.0, None, None), [16.0, 30.2]);

    let text = |width: Option<f64>, border: Option<[u8; 3]>| Scene {
        width: 400.0,
        height: 200.0,
        items: vec![SceneItem::Text(TextScene {
            x: 20.0,
            y: 20.0,
            text: "A text box whose words\nare on two lines".to_owned(),
            size: 11.0,
            width,
            height: None,
            color: [200, 0, 0],
            border,
        })],
    };
    // The words start the padding inside the box: the first line's tall
    // letters end on its baseline, 8 + 1.08 x 11 points down, and the
    // second line is 1.42 x 11 points further.
    let (rows, coloured) = inked_rows(&text(None, None), [0, 0, 400, 200]);
    assert!(coloured);
    assert!(rows.first().is_some_and(|row| (30..34).contains(row)), "{rows:?}");
    assert!(rows.contains(&39) && !rows.contains(&43), "{rows:?}");
    assert!(rows.last().is_some_and(|row| (55..60).contains(row)), "{rows:?}");
    let (before, _) = inked_rows(&text(None, None), [0, 0, 27, 200]);
    assert!(before.is_empty());

    // A box too narrow for its words is drawn as wide as they need, with
    // its line around them.
    let (rows, _) = inked_rows(&text(Some(40.0), Some([0, 0, 0])), [0, 0, 400, 200]);
    let [width, height] = text_box_size("A text box whose words\nare on two lines", 11.0, Some(40.0), None);
    assert!(width > 120.0);
    assert_eq!(rows.first(), Some(&19));
    assert_eq!(rows.last(), Some(&((20.0 + height).round() as usize)));
    let right = (20.0 + width).round() as usize;
    let (edge, _) = inked_rows(&text(Some(40.0), Some([0, 0, 0])), [right - 1, 30, right + 1, 40]);
    assert_eq!(edge.len(), 10);
    let (beyond, _) = inked_rows(&text(Some(40.0), Some([0, 0, 0])), [right + 2, 0, 400, 200]);
    assert!(beyond.is_empty());
}

#[test]
fn a_page_at_600_dpi_is_drawn_in_one_small_band_at_a_time() {
    let scene = scene();
    let mut sink = std::io::sink();
    let done = render_png(
        &scene,
        Options {
            dpi: 600.0,
            band_bytes: 4 << 20,
        },
        &mut sink,
    )
    .unwrap();
    assert_eq!((done.width, done.height), (5100, 6600));
    assert!(done.band_bytes <= 4 << 20);
    assert!(done.bands >= 32);
}

#[test]
fn sizes_out_of_range_are_refused() {
    let mut scene = scene();
    assert!(
        render_png(
            &scene,
            Options {
                dpi: 6000.0,
                band_bytes: 1 << 20
            },
            std::io::sink()
        )
        .is_err()
    );
    scene.width = f64::NAN;
    assert!(render_png(&scene, Options::default(), std::io::sink()).is_err());
}

#[test]
fn smoothing_keeps_the_events_and_the_axis_is_round() {
    let counts = bump(100.0, 10.0, 1000.0);
    let smooth = smoothed(&counts);
    let (before, after): (f32, f32) = (counts.iter().map(|c| *c as f32).sum(), smooth.iter().sum());
    assert!((before - after).abs() / before < 0.01);
    assert!(smoothed(&[]).is_empty());
    assert_eq!(count_axis(730.0), (1000.0, 250.0));
    assert_eq!(count_axis(150.0), (200.0, 50.0));
    assert_eq!(count_axis(0.0), (1.0, 0.25));
}

/// Writes the test page where `FLOWGO_LAYOUT_PNG` says, to look at it.
#[test]
fn write_a_page_to_look_at() {
    if let Ok(path) = std::env::var("FLOWGO_LAYOUT_PNG") {
        let (file, _) = draw(&scene(), 72.0, 8 << 20);
        std::fs::write(path, file).unwrap();
    }
}

#[test]
fn an_svg_has_the_page_in_points_with_shapes_and_one_image_per_density() {
    let scene = scene();
    let mut file = Vec::new();
    render_svg(&scene, &mut file).unwrap();
    let svg = String::from_utf8(file).unwrap();
    assert!(svg.starts_with("<?xml"));
    assert!(svg.contains("width=\"612pt\" height=\"792pt\" viewBox=\"0 0 612 792\""));
    assert!(svg.trim_end().ends_with("</svg>"));
    // One density plot, one image; every element but the root closes itself.
    assert_eq!(svg.matches("<image ").count(), 1);
    let opened = svg.matches('<').count();
    let closed = svg.matches("/>").count() + svg.matches("</svg>").count() * 2 + 1;
    assert_eq!(opened, closed, "every tag is closed");
    // Histograms are filled at 40% and outlined; text is shapes.
    assert!(svg.contains("fill-opacity=\"0.4\""));
    assert!(svg.contains("stroke-linejoin=\"round\""));
    assert!(svg.matches("<path ").count() > 50);
}

/// The objects a PDF's cross-reference table points at, checked to start
/// where it says.
fn pdf_objects(pdf: &[u8]) -> usize {
    let find = |what: &[u8]| pdf.windows(what.len()).rposition(|w| w == what).unwrap();
    let tail = std::str::from_utf8(&pdf[find(b"startxref\n")..]).unwrap();
    let start: usize = tail.lines().nth(1).unwrap().parse().unwrap();
    let table = std::str::from_utf8(&pdf[start..]).unwrap();
    assert!(table.starts_with("xref\n0 "));
    let mut lines = table.lines().skip(1);
    let count: usize = lines.next().unwrap()[2..].parse().unwrap();
    lines.next();
    for number in 1..count {
        let offset: usize = lines.next().unwrap()[..10].parse().unwrap();
        let head = format!("{number} 0 obj\n");
        assert_eq!(
            &pdf[offset..offset + head.len()],
            head.as_bytes(),
            "object {number}"
        );
    }
    count - 1
}

#[test]
fn a_pdf_is_well_formed_and_holds_a_page_per_scene() {
    let scene = scene();
    let mut file = Vec::new();
    render_pdf(&scene, &mut file).unwrap();
    assert!(file.starts_with(b"%PDF-1.4"));
    assert!(file.ends_with(b"%%EOF\n"));
    // Catalog, page tree, one image, the drawing and the page.
    assert_eq!(pdf_objects(&file), 5);
    let text = String::from_utf8_lossy(&file);
    assert!(text.contains("/MediaBox [0 0 612 792]"));
    assert!(text.contains("/ca 0.4"));
    assert!(text.contains("/Interpolate false"));

    let mut writer = PdfWriter::new(Vec::new()).unwrap();
    for _ in 0..3 {
        writer.page(&scene).unwrap();
    }
    assert_eq!(writer.pages(), 3);
    let file = writer.finish().unwrap();
    assert_eq!(pdf_objects(&file), 2 + 3 * 3);
    assert!(String::from_utf8_lossy(&file).contains("/Count 3"));

    assert!(PdfWriter::new(Vec::new()).unwrap().finish().is_err());
    let huge = Scene {
        width: 20_000.0,
        ..scene
    };
    assert!(render_pdf(&huge, std::io::sink()).is_err());
    assert!(render_svg(&huge, std::io::sink()).is_err());
}

#[test]
fn write_vector_pages_to_look_at() {
    if let Ok(path) = std::env::var("FLOWGO_LAYOUT_VECTOR") {
        let scene = scene();
        render_svg(&scene, std::fs::File::create(format!("{path}.svg")).unwrap()).unwrap();
        render_pdf(&scene, std::fs::File::create(format!("{path}.pdf")).unwrap()).unwrap();
        let mut file = std::fs::File::create(format!("{path}.png")).unwrap();
        render_png(
            &scene,
            Options {
                dpi: 144.0,
                band_bytes: 8 << 20,
            },
            &mut file,
        )
        .unwrap();
    }
}

#[test]
fn a_jpeg_is_the_page_as_drawn_whatever_the_bands() {
    let scene = scene();
    let (png_file, _) = draw(&scene, 150.0, 64 << 20);
    let (_, expected) = decode(&png_file);
    // Small bands whose rows are not a multiple of eight, and one band.
    for band_bytes in [200_000, 64 << 20] {
        let mut file = Vec::new();
        let done = render_jpeg(
            &scene,
            Options {
                dpi: 150.0,
                band_bytes,
            },
            92,
            &mut file,
        )
        .unwrap();
        let mut decoder = jpeg_decoder::Decoder::new(std::io::Cursor::new(&file));
        let pixels = decoder.decode().unwrap();
        let info = decoder.info().unwrap();
        assert_eq!(
            (u32::from(info.width), u32::from(info.height)),
            (done.width, done.height)
        );
        assert_eq!(info.pixel_format, jpeg_decoder::PixelFormat::RGB24);
        assert_eq!(pixels.len(), expected.len());
        let total: u64 = pixels
            .iter()
            .zip(&expected)
            .map(|(a, b)| u64::from(a.abs_diff(*b)))
            .sum();
        let mean = total as f64 / pixels.len() as f64;
        assert!(mean < 2.0, "mean difference {mean}");
        // JFIF density: dots per inch.
        assert_eq!(&file[6..11], b"JFIF\0");
        assert_eq!((file[13], u16::from_be_bytes([file[14], file[15]])), (1, 150));
    }
}

#[test]
fn a_jpeg_at_any_quality_decodes() {
    let scene = scene();
    let mut sizes = Vec::new();
    for quality in [1, 50, 100] {
        let mut file = Vec::new();
        render_jpeg(
            &scene,
            Options {
                dpi: 72.0,
                band_bytes: 1 << 20,
            },
            quality,
            &mut file,
        )
        .unwrap();
        jpeg_decoder::Decoder::new(std::io::Cursor::new(&file))
            .decode()
            .unwrap();
        sizes.push(file.len());
    }
    assert!(sizes[0] < sizes[1] && sizes[1] < sizes[2], "{sizes:?}");
}

#[test]
fn a_gate_is_drawn_with_its_name_clear_of_its_events() {
    use flowgo_layout::{OutlineScene, ShareScene};
    let gate = |low: f64, high: f64| OutlineScene {
        label: "Cells".to_owned(),
        points: vec![[low, low], [high, low], [high, high], [low, high]],
        closed: true,
        color: [255, 0, 0],
        dashed: false,
        shares: vec![ShareScene {
            percent: 12.3,
            text: "12.3%".to_owned(),
            color: [0, 0, 255],
        }],
    };
    let draw_with = |outlines: Vec<OutlineScene>| {
        let mut plot = density(60.0, 60.0);
        if let Body::Density { layer, .. } = &mut plot.body {
            layer.counts.iter_mut().for_each(|count| *count = 0);
        }
        plot.outlines = outlines;
        let (left, bottom, side) = (plot.x, plot.y + plot.height, plot.width.min(plot.height));
        assert_eq!(plot.width, plot.height, "the test reads a square plot");
        let scene = Scene {
            width: 400.0,
            height: 400.0,
            items: vec![SceneItem::Plot(plot)],
        };
        let (file, _) = draw(&scene, 72.0, 1 << 20);
        let (info, pixels) = decode(&file);
        let channels = info.line_size / info.width as usize;
        move |from: [f64; 2], to: [f64; 2], blue: bool| {
            let mut found = 0;
            for row in (bottom - to[1] * side) as usize..(bottom - from[1] * side) as usize {
                for column in (left + from[0] * side) as usize..(left + to[0] * side) as usize {
                    let at = &pixels[row * info.line_size + column * channels..][..3];
                    let ink = if blue { [at[2], at[0]] } else { [at[0], at[2]] };
                    found += usize::from(ink[0] > ink[1].saturating_add(50));
                }
            }
            found
        }
    };
    // A large gate: a red line on its side, and the blue words inside.
    let large = draw_with(vec![gate(0.1, 0.9)]);
    assert!(large([0.05, 0.4], [0.15, 0.6], false) > 5);
    assert!(large([0.11, 0.5], [0.89, 0.89], true) > 5);
    // A small one: nothing but its line inside, and the words above.
    let small = draw_with(vec![gate(0.4, 0.5)]);
    assert_eq!(small([0.41, 0.41], [0.49, 0.49], true), 0);
    assert!(small([0.35, 0.51], [0.95, 0.65], true) > 5);
    // Two at one place: the second's words have a line of their own.
    let two = draw_with(vec![gate(0.1, 0.9), gate(0.1, 0.9)]);
    let (one, both) = (
        large([0.11, 0.5], [0.89, 0.89], true),
        two([0.11, 0.5], [0.89, 0.89], true),
    );
    assert!(both > one * 3 / 2, "{one} then {both}");
}

#[test]
fn shapes_and_labels_are_drawn_where_they_are_placed() {
    let shape = |x: f64, shape: Shape| {
        SceneItem::Shape(ShapeScene {
            x,
            y: 20.0,
            width: 40.0,
            height: 40.0,
            shape,
            fill: Some([200, 0, 0]),
            line: None,
        })
    };
    let label = |text: &str, room: f64| {
        SceneItem::Label(LabelScene {
            x: 100.0,
            y: 90.0,
            text: text.to_owned(),
            size: 10.0,
            anchor: 0.5,
            color: [0, 0, 0],
            room,
        })
    };
    let page = |items: Vec<SceneItem>| Scene {
        width: 200.0,
        height: 100.0,
        items,
    };
    let shapes = page(vec![shape(20.0, Shape::Rectangle), shape(100.0, Shape::Ellipse)]);
    let (file, _) = draw(&shapes, 72.0, 1 << 20);
    let (_, pixels) = decode(&file);
    let at = |x: usize, y: usize| <[u8; 3]>::try_from(&pixels[(y * 200 + x) * 3..][..3]).unwrap();
    let (red, white) = ([200, 0, 0], [255, 255, 255]);
    // A rectangle has its corners and an ellipse does not.
    assert_eq!([at(40, 40), at(21, 21), at(19, 40)], [red, red, white]);
    assert_eq!([at(120, 40), at(101, 21), at(141, 40)], [red, white, white]);
    // In narrow bands the page is the same.
    let (banded, done) = draw(&shapes, 72.0, 200 * 4 * 16);
    assert!(done.bands > 1);
    let far = decode(&banded)
        .1
        .iter()
        .zip(&pixels)
        .filter(|(a, b)| a.abs_diff(**b) > 16)
        .count();
    assert_eq!(far, 0);

    // A label is centred on its point, and cut to the room it has.
    let wide = page(vec![label("A heading of many words", 190.0)]);
    let ink = |scene: &Scene, area| inked_rows(scene, area).0.len();
    assert!(ink(&wide, [50, 70, 99, 99]) > 0 && ink(&wide, [101, 70, 150, 99]) > 0);
    let cut = page(vec![label("A heading of many words", 40.0)]);
    assert!(ink(&cut, [80, 70, 120, 99]) > 0);
    assert_eq!(ink(&cut, [0, 0, 79, 100]) + ink(&cut, [121, 0, 200, 100]), 0);
}

#[test]
fn the_shares_of_many_layers_are_written_as_their_range() {
    use flowgo_layout::{OutlineScene, ShareScene};
    let words = |layers: usize| {
        let mut plot = density(60.0, 60.0);
        if let Body::Density { layer, .. } = &mut plot.body {
            layer.counts.iter_mut().for_each(|count| *count = 0);
        }
        plot.outlines = vec![OutlineScene {
            label: "Positive".to_owned(),
            points: vec![[0.3, 0.0], [0.3, 0.92], [0.9, 0.92], [0.9, 0.0]],
            closed: false,
            color: [0, 0, 0],
            dashed: false,
            shares: (0..layers)
                .map(|at| ShareScene {
                    percent: at as f64,
                    text: format!("{at}.0%"),
                    color: [0, 0, 255],
                })
                .collect(),
        }];
        let (top, height, left) = (plot.y, plot.height, plot.x);
        let scene = Scene {
            width: 400.0,
            height: 400.0,
            items: vec![SceneItem::Plot(plot)],
        };
        let (file, _) = draw(&scene, 72.0, 1 << 20);
        let (info, pixels) = decode(&file);
        let channels = info.line_size / info.width as usize;
        // The lowest row with blue letters, as a share of the plot's height.
        (top as usize..(top + height) as usize)
            .filter(|row| {
                (left as usize..400).any(|column| {
                    let at = &pixels[row * info.line_size + column * channels..][..3];
                    at[2] > at[0].saturating_add(50)
                })
            })
            .max()
            .map(|row| (row as f64 - top) / height)
    };
    // A few layers: a share each, in the layer's colour, in the upper half.
    let few = words(3).unwrap();
    assert!(few < 0.55, "{few}");
    // Many: one line of black words for all.
    assert_eq!(words(64), None);
}
