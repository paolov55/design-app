use tandem_icons::Icon;

#[test]
fn every_icon_is_a_tintable_24px_svg() {
    for icon in Icon::ALL {
        let svg = icon.svg();
        assert!(svg.contains(r#"viewBox="0 0 24 24""#), "{}", icon.name());
        for part in svg.split(r##"="#"##).skip(1) {
            assert!(
                part.starts_with("FFFFFF"),
                "{} uses a fixed colour",
                icon.name()
            );
        }
    }
}

#[cfg(feature = "raster")]
#[test]
fn every_icon_renders_inside_its_box() {
    for icon in Icon::ALL {
        let px = icon.rgba(48);
        let alpha = |x: usize, y: usize| px[(y * 48 + x) * 4 + 3];
        assert!(px.chunks(4).any(|p| p[3] > 200), "{} is blank", icon.name());
        for i in 0..48 {
            let edge = [alpha(i, 0), alpha(i, 47), alpha(0, i), alpha(47, i)];
            assert!(
                edge.iter().all(|a| *a == 0),
                "{} touches the edge",
                icon.name()
            );
        }
    }
}
