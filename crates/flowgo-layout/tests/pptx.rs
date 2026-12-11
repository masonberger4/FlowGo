//! Writes decks of made-up pages and reads the ZIP package back.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::Cursor;

use flowgo_layout::pptx::Deck;
use flowgo_layout::{Options, Scene, SceneItem, TextScene, render_png};

fn page(words: &str) -> Scene {
    Scene {
        width: 612.0,
        height: 792.0,
        items: vec![SceneItem::Text(TextScene {
            x: 72.0,
            y: 72.0,
            text: words.to_owned(),
            size: 14.0,
            width: None,
            height: None,
            color: [0, 0, 0],
            border: Some([0, 0, 0]),
        })],
    }
}

fn u16_at(bytes: &[u8], at: usize) -> usize {
    usize::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]))
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

/// Reads a ZIP of stored entries through its central directory, checking
/// each entry's local header and checksum on the way.
fn entries(file: &[u8]) -> Vec<(String, Vec<u8>)> {
    let end = file.len() - 22;
    assert_eq!(u32_at(file, end), 0x0605_4b50, "end of central directory");
    let count = u16_at(file, end + 10);
    let mut at = u32_at(file, end + 16) as usize;
    assert_eq!(at + u32_at(file, end + 12) as usize, end);
    let mut out = Vec::new();
    for _ in 0..count {
        assert_eq!(u32_at(file, at), 0x0201_4b50);
        let crc = u32_at(file, at + 16);
        let size = u32_at(file, at + 20) as usize;
        let name_len = u16_at(file, at + 28);
        let local = u32_at(file, at + 42) as usize;
        let name = String::from_utf8(file[at + 46..at + 46 + name_len].to_vec()).unwrap();
        assert_eq!(u32_at(file, local), 0x0403_4b50);
        assert_eq!(u16_at(file, local + 8), 0, "stored");
        assert_eq!(u32_at(file, local + 14), crc, "{name}: local checksum");
        assert_eq!(u32_at(file, local + 18) as usize, size, "{name}: local size");
        let data_at = local + 30 + u16_at(file, local + 26) + u16_at(file, local + 28);
        let data = file[data_at..data_at + size].to_vec();
        assert_eq!(crc32fast::hash(&data), crc, "{name}: checksum");
        out.push((name, data));
        at += 46 + name_len;
    }
    out
}

fn text<'a>(parts: &'a [(String, Vec<u8>)], name: &str) -> &'a str {
    let (_, data) = parts
        .iter()
        .find(|(n, _)| n == name)
        .unwrap_or_else(|| panic!("no part {name}"));
    std::str::from_utf8(data).unwrap()
}

#[test]
fn a_deck_has_a_slide_per_page_with_the_page_as_drawn() {
    let options = Options {
        dpi: 72.0,
        band_bytes: 1 << 16,
    };
    let pages = [page("first"), page("second & <third>"), page("third")];
    let mut deck = Deck::new(Cursor::new(Vec::new()), 612.0, 792.0).unwrap();
    for (at, scene) in pages.iter().enumerate() {
        let slide = deck
            .add(scene, options, &format!("Sample \"{at}\" & co"))
            .unwrap();
        assert_eq!((slide.rendered.width, slide.rendered.height), (612, 792));
    }
    assert_eq!(deck.slides(), 3);
    let file = deck.finish().unwrap().into_inner();
    let parts = entries(&file);

    for name in [
        "[Content_Types].xml",
        "_rels/.rels",
        "ppt/presentation.xml",
        "ppt/_rels/presentation.xml.rels",
        "ppt/slideMasters/slideMaster1.xml",
        "ppt/slideLayouts/slideLayout1.xml",
        "ppt/theme/theme1.xml",
    ] {
        assert!(text(&parts, name).starts_with("<?xml"), "{name}");
    }

    // Each picture is the same PNG the renderer makes on its own.
    for (at, scene) in pages.iter().enumerate() {
        let mut alone = Vec::new();
        render_png(scene, options, &mut alone).unwrap();
        let (_, image) = parts
            .iter()
            .find(|(n, _)| *n == format!("ppt/media/image{}.png", at + 1))
            .unwrap();
        assert_eq!(*image, alone);
        let slide = text(&parts, &format!("ppt/slides/slide{}.xml", at + 1));
        assert!(
            slide.contains(r#"<a:ext cx="7772400" cy="10058400"/>"#),
            "{slide}"
        );
        assert!(slide.contains(&format!("descr=\"Sample &quot;{at}&quot; &amp; co\"")));
        assert!(text(&parts, "[Content_Types].xml").contains(&format!("/ppt/slides/slide{}.xml", at + 1)));
    }

    let presentation = text(&parts, "ppt/presentation.xml");
    assert!(presentation.contains(r#"<p:sldSz cx="7772400" cy="10058400"/>"#));
    assert_eq!(presentation.matches("<p:sldId ").count(), 3);
    assert!(text(&parts, "ppt/_rels/presentation.xml.rels").contains(r#"Id="rId8" "#));
}

#[test]
fn a_page_larger_than_the_slide_is_made_smaller_to_fit() {
    let options = Options {
        dpi: 36.0,
        band_bytes: 1 << 16,
    };
    let mut big = page("tall");
    big.height = 792.0 * 6.0;
    let mut deck = Deck::new(Cursor::new(Vec::new()), 612.0, 792.0).unwrap();
    deck.add(&page("one"), options, "one").unwrap();
    deck.add(&big, options, "tall").unwrap();
    let parts = entries(&deck.finish().unwrap().into_inner());
    let slide = text(&parts, "ppt/slides/slide2.xml");
    // A sixth as wide and as high as the page, centred across the slide.
    assert!(
        slide.contains(r#"<a:off x="3238500" y="0"/><a:ext cx="1295400" cy="10058400"/>"#),
        "{slide}"
    );
}

#[test]
fn an_empty_deck_is_still_a_package() {
    let parts = entries(
        &Deck::new(Cursor::new(Vec::new()), 10.0, 1e6)
            .unwrap()
            .finish()
            .unwrap()
            .into_inner(),
    );
    let presentation = text(&parts, "ppt/presentation.xml");
    assert!(!presentation.contains("sldIdLst"));
    assert!(presentation.contains(r#"<p:sldSz cx="914400" cy="51206400"/>"#));
}
