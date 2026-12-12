//! Reuse one shader-readable copy of the current Direct3D attachment.
use super::{frame::Target, glass};
use anyhow::{Context as _, Result};
use windows::{Win32::Graphics::Direct3D11::*, core::Interface as _};

pub(crate) struct Backdrop {
    texture: ID3D11Texture2D,
    view: Option<ID3D11ShaderResourceView>,
}

pub(crate) fn snapshot(
    cache: &mut Option<Backdrop>,
    target: &Target<'_>,
    quads: &[gpui::Quad],
) -> Result<Option<ID3D11ShaderResourceView>> {
    let context = target.device_context;
    let mut attachments = [None];
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: query the live attachment on the rendering thread. The COM
    // references keep both the view and its resource alive through the copy.
    let source = unsafe {
        context.OMGetRenderTargets(Some(&mut attachments), None);
        let view = attachments[0]
            .as_ref()
            .context("glass needs a render target")?;
        let texture: ID3D11Texture2D = view.GetResource()?.cast()?;
        texture.GetDesc(&mut desc);
        texture
    };
    if cache.as_ref().is_none_or(|cached| {
        let mut previous = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: the cached texture owns a live COM reference.
        unsafe { cached.texture.GetDesc(&mut previous) };
        previous.Width != desc.Width
            || previous.Height != desc.Height
            || previous.Format != desc.Format
    }) {
        let mut texture = None;
        let mut view = None;
        desc.BindFlags = D3D11_BIND_SHADER_RESOURCE.0 as u32;
        desc.MiscFlags = 0;
        // SAFETY: single-sampled color target dimensions and format are
        // preserved. The shader view is created on the same device.
        unsafe {
            target
                .device
                .CreateTexture2D(&desc, None, Some(&mut texture))?
        };
        let texture = texture.context("glass snapshot allocation failed")?;
        // SAFETY: the texture above was allocated for shader reads.
        unsafe {
            target
                .device
                .CreateShaderResourceView(&texture, None, Some(&mut view))?
        };
        *cache = Some(Backdrop { texture, view });
    }
    let cached = cache.as_ref().unwrap();
    if let Some([left, top, right, bottom]) = glass::region(quads, desc.Width, desc.Height) {
        let region = D3D11_BOX {
            left,
            top,
            right,
            bottom,
            front: 0,
            back: 1,
        };
        // SAFETY: distinct textures on this device with identical dimensions
        // and format. The box is clipped to both textures.
        unsafe {
            context.CopySubresourceRegion(
                &cached.texture,
                0,
                left,
                top,
                0,
                &source,
                0,
                Some(&region),
            )
        };
    }
    Ok(cached.view.clone())
}
