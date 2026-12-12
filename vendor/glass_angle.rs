use gpui::Quad;

pub(crate) fn angle(quad: &Quad) -> Option<f32> {
    // SAFETY: GPUI 0.1.19 Background is repr(C): two u32 tags, Hsla, angle,
    // two LinearColorStops and a u32 pad. Both reads are aligned and in bounds.
    const {
        assert!(size_of::<gpui::Background>() == 72);
    }
    let (tag, angle) = unsafe {
        let base = (&raw const quad.background).cast::<u32>();
        (base.read(), base.add(6).cast::<f32>().read())
    };
    (tag == 1 && (-7340.0..=-7331.0).contains(&angle)).then_some(angle)
}
