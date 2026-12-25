//! Runs the real network when `LAMA_WEIGHTS` names the downloaded file:
//! `LAMA_WEIGHTS=... cargo test --release -p inpaint-model -- --ignored --nocapture`.

#[test]
#[ignore = "needs the 208 MB weights"]
fn a_hole_in_stripes_is_drawn_as_stripes() {
    let weights = std::fs::read(std::env::var("LAMA_WEIGHTS").expect("LAMA_WEIGHTS")).unwrap();
    assert_eq!(weights.len() as u64, inpaint_model::BYTES);
    let side = inpaint_model::SIDE as usize;
    let stripe = |x: usize| {
        if (x / 32).is_multiple_of(2) {
            40u8
        } else {
            210
        }
    };
    let rgb: Vec<[u8; 3]> = (0..side * side).map(|i| [stripe(i % side); 3]).collect();
    let hole: Vec<bool> = (0..side * side)
        .map(|i| (180..330).contains(&(i % side)) && (180..330).contains(&(i / side)))
        .collect();
    let dirty: Vec<[u8; 3]> = rgb
        .iter()
        .zip(&hole)
        .map(|(p, h)| if *h { [255, 0, 0] } else { *p })
        .collect();
    let started = std::time::Instant::now();
    let out = inpaint_model::redraw(&weights, &dirty, &hole).expect("the network runs");
    let error: f64 = (0..side * side)
        .filter(|i| hole[*i])
        .map(|i| f64::from(out[i][0].abs_diff(rgb[i][0])))
        .sum::<f64>()
        / hole.iter().filter(|h| **h).count() as f64;
    let peak = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let peak = peak.lines().find(|l| l.starts_with("VmHWM")).unwrap_or("");
    println!("{:?}, error {error:.1}, {peak}", started.elapsed());
    assert!(error < 25.0, "error {error}");
}
