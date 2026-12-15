// Shared source for the native GPUI shaders. Run scripts/generate-glass.py.
// Use Slang preprocessing only: the native compilers must see the original
// floating-point expressions, resource bindings and texture accesses.
#ifdef WGSL
#define FN(T, name, args) fn name args -> T
#define ARG(T, name) name: T
#define LET(T, name) let name: T
#define VAR(T, name) var name: T
#define AUTO(T, name) let name
#define PICK(c, a, b) select(b, a, c)
#define SPLAT2(x) vec2f(x)
#define SPLAT3(x) vec3f(x)
#define SPLAT3_CALL(x) vec3f(x)
#define float f32
#define float2 vec2f
#define float3 vec3f
#define float4 vec4f
#define V2 vec2<f32>
#define V3 vec3<f32>
#define PAIR(x) V2(x)
#define VIEWPORT globals.viewport_size
#define SAMPLE(uv) textureSampleLevel(t_sprite, s_sprite, uv, 0.0)
#else
#define FN(T, name, args) T name args
#define ARG(T, name) T name
#define LET(T, name) T name
#define VAR(T, name) T name
#define AUTO(T, name) T name
#define PICK(c, a, b) (c ? a : b)
#define SPLAT2(x) (x).xx
#define SPLAT3(x) (x).xxx
#define SPLAT3_CALL(x) x.xxx
#define V2 float2
#define V3 float3
#define PAIR(x) float2(x, x)
#define VIEWPORT global_viewport_size
#define SAMPLE(uv) t_sprite.SampleLevel(s_sprite, uv, 0.0)
#endif

#ifdef HLSL
#define POINT local_point
#define mix lerp
#define fract frac
#else
#define POINT point
#endif

#define ARC smoothstep(0.85, 1.0, max(ratio.x, ratio.y))
#define EXPONENT(t) mix(4.6, 2.0, t)

BEGIN(corners)
FN(float, corner_exponent, (ARG(V2, radius), ARG(V2, half_size))) {
#ifdef HLSL
    AUTO(V2, ratio) = radius / max(half_size, 1e-6);
#else
    AUTO(V2, ratio) = radius / max(half_size, V2(1e-6));
#endif
#ifdef WGSL
    AUTO(float, arc) = ARC;
    return select(EXPONENT(arc), 2.0, all(radius == V2(0.0)));
#else
    return all(radius == 0.0) ? 2.0 : EXPONENT(ARC);
#endif
}

// Gradient normalization gives a pixel-space distance at the antialiased edge.
FN(V3, superellipse_corner, (ARG(V2, POINT), ARG(V2, radius), ARG(float, exponent))) {
    AUTO(V2, unit) = POINT / radius;
    AUTO(V2, powers) = pow(unit, PAIR(exponent));
    AUTO(float, norm) = pow(powers.x + powers.y, 1.0 / exponent);
    AUTO(V2, gradient) = pow(unit / max(norm, 1e-6), PAIR(exponent - 1.0)) / radius;
    AUTO(float, magnitude) = max(length(gradient), 1e-6);
    return V3((norm - 1.0) / magnitude, gradient / magnitude);
}

FN(float, quad_sdf_impl, (ARG(V2, POINT), ARG(float, radius), ARG(float, exponent))) {
    if (radius > 0.0 && POINT.x > 0.0 && POINT.y > 0.0) {
        return superellipse_corner(POINT, PAIR(radius), exponent).x;
    }
    return max(POINT.x, POINT.y) - radius;
}
END(corners)

// The binomial footprint is identical. Preserve the original accumulation
// order for prefiltered textures (Metal) and direct snapshot reads.
#ifdef METAL
#define TAP(p) backdrop_blur.sample(linear_clamp, p).rgb
#else
#define TAP(p) glass_sample(p)
#endif
#define CENTER_WEIGHT 0.25
#define AXIS_WEIGHT 0.125
#define CORNER_WEIGHT 0.0625
#define AXES(p) TAP(p+dx) + TAP(p-dx) + TAP(p+dy) + TAP(p-dy)
#define DIAGONALS(p) TAP(p+dx+dy) + TAP(p-dx-dy) + TAP(p+dx-dy) + TAP(p-dx+dy)

#define TINT_WARP 0.35
#define DENSE_TINT 0.94
#define MENU_LUMA(y) 0.127 + 0.448 * y
#define SHEEN_FADE(y) smoothstep(0.35, 0.85, y)
#define ACTIVE_TINT(y) 0.86 + 0.24 * y
// Overlap loss of detail with loss of contrast. A bright, fully blurred
// middle band turns adjacent glyphs into isolated pools of light.
#define SOFTEN(t) smoothstep(0.04, 0.82, t)
#define FADE(t) smoothstep(0.14, 1.0, t)
#define SPAN_RADIUS(t) min(span * 0.065, 5.0) * smoothstep(0.12, 0.82, t)
#define PROFILE(t) clamp(1.0 - t, 0.0, 0.9995)
#define COSINE(slope) 1.0 / sqrt(1.0 + slope * slope)
#define VIBRANCY 1.14
#define REFLECTION_REACH 0.65
#define REFLECTION_GAIN 0.34
#define REFLECTION_MAX 0.32
#define ABSORPTION(path) 0.85 + 0.18 * (path - 1.0)
#define BEZEL(side) clamp(side * 0.38, 18.0, 50.0)
#define BEZEL_HEIGHT 0.72
#define THICKNESS 0.92
#define LUMA float3(0.2126, 0.7152, 0.0722)
#define LIGHT float2(-0.34896, -0.93714)
#define FRESNEL(cosine) 0.04 + 0.96 * pow(1.0 - cosine, 5.0)
#define GAIN(luminance) PICK(dark, 0.065, 0.09) * (0.45 + 0.85 * luminance)
#define KEY(ndotl) pow(max(ndotl, 0.0), 5.0)
#define COUNTER(ndotl) pow(max(-ndotl, 0.0), 7.0)
#define RIM 1.0 - smoothstep(0.0, 2.2, depth)
#define DARK_KNEE 0.34
#define LIGHT_KNEE 0.62
#define DARK_ROLL 3.6
#define LIGHT_ROLL 3.2
#define DARK_GAIN 0.88
#define LIGHT_GAIN 0.78
#define BODY_KNEE 0.18
#define BODY_ROLL 0.08
#define BODY_FADE smoothstep(0.0, 3.0, depth)

// The Metal pass samples separate sharp, Gaussian and diffuse textures.
// Preserve its rounding, tint curve, and prefiltered sampling paths.
#ifdef METAL
BEGIN(edge)
    float softening = SOFTEN(edge_t);
    float falloff = FADE(edge_t);
    float coverage = mix(softening, 1.0, falloff);
END(edge)
BEGIN(blur)
    float radius = SPAN_RADIUS(edge_t);
    float2 dx = float2(radius * inv_vp.x, 0.0);
    float2 dy = float2(0.0, radius * inv_vp.y);
    float3 blurred = TAP(base_uv) * CENTER_WEIGHT;
    blurred += AXIS_WEIGHT * (AXES(base_uv));
    blurred += CORNER_WEIGHT * (DIAGONALS(base_uv));
END(blur)
BEGIN(bezel)
  float bezel_w = BEZEL(min_dim);
  if (frosted) {
    // Finish the optical bevel before the flat, unshifted body of the panel.
    bezel_w = min(bezel_w, material_parameter);
  }
  float bezel_h = bezel_w * BEZEL_HEIGHT;
  float glass_thickness = bezel_w * THICKNESS;
  float max_interior = min(half_size.x, half_size.y);
  float t = clamp(depth / bezel_w, 0.0, 1.0);
  float axis_fade = smoothstep(max_interior, max_interior * 0.40, depth);

  // Convex squircle height h(t) = (1 - (1 - t)^4)^(1/4) and analytical slope dh/dt
  float x = PROFILE(t);
  float x4 = x * x * x * x;
  float h = pow(max(1.0 - x4, 1e-5), 0.25);
  float dh_dt = (x * x * x) / max(h * h * h, 1e-4);
  float abs_slope = dh_dt * (bezel_h / bezel_w);
  float cos_theta = COSINE(abs_slope);
END(bezel)
BEGIN(tinted)
    // The diffuse texture removes fine detail before refraction or tint.
    float device_scale = max(material_parameter, 1e-4);
    float warp = disp_g * TINT_WARP;
    if (dark) {
      float soft_warp = 4.0 * device_scale * (1.0 - smoothstep(0.0, 23.0, depth / device_scale));
      warp = max(min(warp, 6.0 * device_scale), soft_warp);
    }
    float2 uv_t = clamp(base_uv - n * warp * inv_vp, float2(0.001), float2(0.999));
    float3 base = backdrop_diffuse.sample(linear_clamp, uv_t).rgb;
    float point_depth = depth / device_scale;
    float bottom = max(n.y, 0.0);
    float rim_width = 3.0 + 2.0 * bottom;
    if (point_depth < rim_width) {
      // The rim catches nearby artwork before the more diffuse body takes over.
      float2 rim_uv = base_uv + n * (4.5 + 2.0 * bottom - 0.5 * point_depth) * device_scale * inv_vp;
      float rim_mix = (0.50 + 0.16 * bottom - 0.20 * max(-n.y, 0.0)) *
                      (1.0 - smoothstep(0.35, rim_width, point_depth));
      base = mix(base, backdrop_blur.sample(linear_clamp, rim_uv).rgb, rim_mix);
    }
    float3 color;
    if (tint_strength >= DENSE_TINT) {
      color = mix(base, tint_rgba.rgb, tint_strength);
    } else {
      float base_luma = dot(base, LUMA);
      if (!dark && base_luma < LIGHT_KNEE) {
        float deficit = LIGHT_KNEE - base_luma;
        float target = LIGHT_KNEE - (deficit / (1.0 + deficit * 3.5)) * 0.55;
        base = clamp(base + float3(target - base_luma), 0.0, 1.0);
        base_luma = target;
      }
      float chroma = max(base.r, max(base.g, base.b)) - min(base.r, min(base.g, base.b));
      // Preserve color even in dark artwork and roll off highlights under white labels.
      float toe = 0.012 * smoothstep(0.02, 0.10, base_luma) * (1.0 - smoothstep(0.08, 0.27, base_luma));
      float body_luma = dark ? MENU_LUMA(base_luma) + toe - 0.030 * smoothstep(0.76, 1.0, base_luma)
                             : base_luma;
      float color_gain = 0.445 + 0.12 * base_luma + 0.43 * min(chroma, 0.55)
        - 0.14 * (1.0 - smoothstep(0.05, 0.22, base_luma)) - 0.20 * smoothstep(0.55, 0.95, chroma);
      float warmth = base.r - base.b;
      color_gain += 0.045 * smoothstep(0.03, 0.24, warmth) - 0.025 * smoothstep(0.02, 0.28, -warmth);
      float sat_scale = dark ? color_gain
                             : mix(1.16, 0.88, smoothstep(0.10, 0.45, chroma));
      float3 transmitted = clamp(float3(body_luma) + (base - float3(base_luma)) * sat_scale, 0.0, 1.0);
      color = mix(transmitted, tint_rgba.rgb, tint_strength);
    }
END(tinted)
BEGIN(reflection)
  float base_luma = dot(color, LUMA);
  color = clamp(mix(float3(base_luma), color, VIBRANCY), 0.0, 1.0);

  // 3. Grazing-angle Fresnel environment reflection (picks up glowing rim color from
  //    adjacent artwork/background along the curved walls, 1 cached L1 tap)
  float fresnel_raw = FRESNEL(cos_theta);
  float rim_env_mask = fresnel_raw * (1.0 - t) * axis_fade;
  if (rim_env_mask > 0.004) {
    float2 env_uv = clamp(base_uv + n * (bezel_w * REFLECTION_REACH) * inv_vp, float2(0.001), float2(0.999));
    float3 env_col = backdrop_blur.sample(linear_clamp, env_uv).rgb;
    color = mix(color, env_col, clamp(rim_env_mask * REFLECTION_GAIN, 0.0, REFLECTION_MAX));
  }

  // 4. Beer-Lambert optical path depth: rays traversing the steeper bevel travel a
  //    longer path through glass, naturally deepening edge volume while keeping center clear
  float optical_path = clamp(1.0 / cos_theta_t, 1.0, 2.2);
  float beer_tint = clamp(tint_strength * (ABSORPTION(optical_path)), 0.0, 0.96);

  float luma = dot(color, LUMA);
  float3 adaptive_tint;
  if (frosted) {
    color = float3(luma);
  }
  if (frosted) {
    adaptive_tint = tint_rgba.rgb;
  } else if (active) {
    float lift = dark ? 0.10 : 0.0;
    adaptive_tint = clamp(tint_rgba.rgb * (ACTIVE_TINT(luma)) + lift, 0.0, 1.0);
  } else if (dark) {
    // Clear, untinted crystal glass over dark regions: a whisper of luminous sheen
    // that fades out over bright regions so highlights never wash out white text.
    float bright_fade = 1.0 - SHEEN_FADE(luma);
    float clear_sheen = 0.82 * bright_fade + 0.42 * (1.0 - bright_fade);
    adaptive_tint = float3(clear_sheen);
  } else {
    float bright = 0.95 + luma * 0.04;
    adaptive_tint = float3(bright);
  }
  color = mix(color, adaptive_tint, frosted ? tint_strength : beer_tint);
END(reflection)
BEGIN(contrast)
  float cur_luma = dot(color, LUMA);
  if (dark && !active && cur_luma > DARK_KNEE) {
    float excess = cur_luma - DARK_KNEE;
    float target_luma = DARK_KNEE + (excess / (1.0 + excess * DARK_ROLL)) * DARK_GAIN;
    float scale = target_luma / max(cur_luma, 1e-4);
    float3 compressed = color * scale;
    float desat = smoothstep(0.45, 0.95, cur_luma) * 0.20;
    color = mix(compressed, float3(target_luma), desat);
    luma = target_luma;
  } else if (!dark && !active && cur_luma < LIGHT_KNEE) {
    float deficit = LIGHT_KNEE - cur_luma;
    float target_luma = LIGHT_KNEE - (deficit / (1.0 + deficit * LIGHT_ROLL)) * LIGHT_GAIN;
    color = clamp(color + float3(target_luma - cur_luma), 0.0, 1.0);
    luma = target_luma;
  }
END(contrast)
BEGIN(lighting)
  float caustic_band = smoothstep(0.02, 0.28, t) * smoothstep(0.88, 0.22, t) * axis_fade;
  float caustic_gain = caustic_band * GAIN(luma);
  color = clamp(color + color * caustic_gain + float3(caustic_gain * 0.35), 0.0, 1.0);

  float2 light_dir = LIGHT;
  float ndotl = dot(n, light_dir);
  float bevel = clamp(min_dim * 0.08, 3.5, 7.5);
  float bevel_band = 1.0 - smoothstep(0.0, 1.0, clamp(depth / bevel, 0.0, 1.0));
  float key_lobe = KEY(ndotl);
  float counter_lobe = COUNTER(ndotl) * 0.42;
  float edge_px = RIM;
END(lighting)
BEGIN(body)
    float brightness = sqrt(dot(toward_foreground * toward_foreground, LUMA));
    float excess = max(brightness - BODY_KNEE, 0.0);
    float rolloff = 1.0 - 1.0 / (1.0 + excess / BODY_ROLL);
    float gain = 1.0 - BODY_FADE * excess / max(brightness, 1e-4) * rolloff;
END(body)
#else
BEGIN(snapshot)
// Snapshot coordinates are in device pixels. Clamp texel centers even on
// renderers whose atlas sampler wraps at the edge of the window.
FN(float3, glass_sample, (ARG(float2, p))) {
    LET(float2, viewport) = VIEWPORT;
    LET(float2, uv) = clamp(p, SPLAT2(0.5), viewport - 0.5) / viewport;
    return SAMPLE(uv).rgb;
}

// Binomial filter, widened progressively for edge fades and tinted menus.
FN(float3, glass_blur, (ARG(float2, p), ARG(float, radius))) {
    LET(float2, dx) = float2(radius, 0.0);
    LET(float2, dy) = float2(0.0, radius);
    return TAP(p) * CENTER_WEIGHT + (AXES(p)) * AXIS_WEIGHT + (DIAGONALS(p)) * CORNER_WEIGHT;
}

FN(float, glass_displacement, (ARG(float, si), ARG(float, ci), ARG(float, ior), ARG(float, thickness))) {
    LET(float, st) = si / ior;
    LET(float, ct) = sqrt(1.0 - st * st);
    return thickness * max(si * ct - ci * st, 0.0) / max(ci * ct + si * st, 0.00001);
}

FN(float4, glass_color, (ARG(Quad, quad), ARG(float2, p))) {
    VAR(Background, bg) = quad.background;
    VAR(Bounds, bounds) = quad.bounds;
    LET(float, mode) = -bg.gradient_angle_or_pattern_height;
    LET(float4, tint) = hsla_to_rgba(bg.colors[0].color);
    LET(float, param) = bg.colors[1].percentage;
    LET(float2, size) = bounds.size;
    LET(float2, local) = p - bounds.origin;
    if (mode >= 7335.0 && mode <= 7338.0) {
        LET(bool, horizontal) = mode >= 7337.0;
        LET(bool, leading) = mode == 7335.0 || mode == 7337.0;
        LET(float2, axis) = float2(PICK(horizontal, 1.0, 0.0), PICK(horizontal, 0.0, 1.0));
        LET(float, span) = max(dot(size, axis), 1.0);
        LET(float, progress) = dot(local, axis) / span;
        LET(float, edge) = PICK(leading, 1.0-progress, progress);
        LET(float, fade) = FADE(edge);
        LET(float, coverage) = mix(SOFTEN(edge), 1.0, fade);
        LET(float, radius) = SPAN_RADIUS(edge);
        VAR(float3, clean) = tint.rgb;
        if (param < 0.25) {
            LET(float, offset) = PICK(leading, -progress*span - 2.0, (1.0-progress)*span + 2.0);
            clean = glass_sample(p + axis * offset);
        } else {
            LET(float, angle) = bg.colors[0].percentage;
            bg.gradient_angle_or_pattern_height = 180.0;
            if (angle < 0.0) {
                bg.gradient_angle_or_pattern_height = 90.0;
            } else if (param > 0.75) {
                bg.gradient_angle_or_pattern_height = angle * 360.0;
                bounds.origin = SPLAT2(0.0);
                bounds.size = VIEWPORT;
            }
            bg.colors[0].percentage = 0.0;
            bg.colors[1].percentage = 1.0;
            clean = background_color(prepare_background(bg), bg, bounds, p).rgb;
        }
        return float4(mix(glass_blur(p, radius), clean, fade/max(coverage, 0.0001)), coverage*tint.a);
    }

    LET(bool, tinted) = mode >= 7339.0;
    LET(bool, frosted) = mode == 7333.0 || mode == 7334.0;
    LET(bool, dark) = mode == 7331.0 || mode == 7333.0 || mode == 7339.0;
    LET(bool, active_lens) = !tinted && !frosted && param > 0.5;
    LET(float, short_side) = min(size.x, size.y);
    LET(float, radius) = bg.colors[1].color.l * short_side;
    LET(float2, center) = local - size*0.5;
    LET(float2, corner) = abs(center) - size*0.5 + radius;
    VAR(float, distance_field) = max(corner.x, corner.y) - radius;
    VAR(float2, normal) = float2(PICK(corner.x > corner.y, 1.0, 0.0), PICK(corner.x > corner.y, 0.0, 1.0));
    if (radius > 0.0 && min(corner.x, corner.y) > 0.0) {
        LET(float2, radii) = SPLAT2(radius);
        LET(float3, sdf) = superellipse_corner(corner, radii, corner_exponent(radii, size*0.5));
        distance_field = sdf.x;
        normal = sdf.yz;
    }
    normal *= sign(center);
    LET(float, depth) = max(-distance_field, 0.0);
    LET(float, coverage) = 1.0 - smoothstep(-0.75, 0.75, distance_field);

    // Quartic bevel and Snell displacement. Frosted panels have an
    // unshifted interior, independent of the radius of their corners.
    VAR(float, bezel) = BEZEL(short_side);
    if (frosted) { bezel = min(bezel, max(param, 0.001)); }
    LET(float, x) = PROFILE(depth/bezel);
    LET(float, h) = pow(1.0-x*x*x*x, 0.25);
    LET(float, slope) = BEZEL_HEIGHT*x*x*x / max(h*h*h, 0.0001);
    LET(float, ci) = COSINE(slope);
    LET(float, si) = slope*ci;
    LET(float, st) = si/1.50;
    LET(float, ct) = sqrt(1.0-st*st);
    LET(float, thickness) = bezel*(h*BEZEL_HEIGHT+THICKNESS)*(1.0-smoothstep(short_side*0.2,short_side*0.5,depth));
    LET(float, warp) = glass_displacement(si, ci, 1.50, thickness);
    LET(float2, refracted) = p-normal*warp*PICK(tinted, TINT_WARP, 1.0);
    LET(float, blur) = PICK(tinted, min(8.0*param, 20.0), 2.5);
    VAR(float3, color) = glass_blur(refracted, blur);
    LET(float3, weights) = LUMA;
    LET(float, density) = clamp(bg.colors[0].percentage, 0.0, 0.96);
    if (tinted) {
        color = (color + glass_blur(refracted+float2(0.41,0.27)*blur, blur*0.55)
            + glass_blur(refracted-float2(0.41,0.27)*blur, blur*0.55))/3.0;
        if (dark && density < DENSE_TINT) {
            LET(float, y) = dot(color, weights);
            color = saturate(SPLAT3(MENU_LUMA(y))+(color-y)*0.65);
        }
        color = mix(color, tint.rgb, density);
    } else {
        if (x > 0.001) {
            LET(float2, red) = p - normal * glass_displacement(si, ci, 1.43, thickness);
            LET(float2, blue) = p - normal * glass_displacement(si, ci, 1.59, thickness);
            LET(float3, sharp) = float3(glass_sample(red).r, glass_sample(refracted).g, glass_sample(blue).b);
            color = mix(color, sharp, pow(x, 1.45) * PICK(frosted, 0.18, 0.82));
            LET(float, fresnel) = (FRESNEL(ci)) * x;
            color = mix(color, glass_sample(p + normal * bezel * REFLECTION_REACH), min(fresnel * REFLECTION_GAIN, REFLECTION_MAX));
        }
        LET(float, y) = dot(color,weights);
        if (frosted) {
            color = mix(SPLAT3(y), tint.rgb, density);
        } else {
            VAR(float3, sheen) = SPLAT3(0.95+0.04*y);
            if (dark) { sheen = SPLAT3_CALL(mix(0.82,0.42,SHEEN_FADE(y))); }
            if (active_lens) { sheen = saturate(tint.rgb*(ACTIVE_TINT(y))+PICK(dark, 0.1, 0.0)); }
            color = mix(saturate(mix(SPLAT3(y), color, VIBRANCY)), sheen, density*(ABSORPTION(1.0/ct)));
        }
    }
    LET(float, luma) = dot(color,weights);
    if (!active_lens && dark && !tinted && luma > DARK_KNEE) {
        LET(float, excess) = luma-DARK_KNEE;
        color *= (DARK_KNEE+DARK_GAIN*excess/(1.0+DARK_ROLL*excess))/luma;
    } else if (!active_lens && !dark && luma < LIGHT_KNEE) {
        LET(float, deficit) = LIGHT_KNEE-luma;
        color = saturate(color+deficit-LIGHT_GAIN*deficit/(1.0+LIGHT_ROLL*deficit));
    }
    if (!tinted) {
        LET(float, band) = smoothstep(0.02, 0.28, 1.0-x) * (1.0-smoothstep(0.22, 0.88, 1.0-x));
        LET(float, gain) = band * GAIN(luma);
        color = saturate(color + (color + 0.35) * gain);
    }
    LET(float, light) = dot(normal,LIGHT);
    LET(float, glint) = KEY(light)+0.42*COUNTER(light);
    LET(float, rim) = (RIM)*PICK(frosted, 0.0, 0.15);
    color = mix(color,SPLAT3(1.0),rim+glint*0.30*(1.0-smoothstep(0.0,5.0,depth)));
    if (!tinted && !frosted && fract(param) > 0.1) {
        LET(float3, body) = mix(color, 1.0-color, PICK(dark, 0.0, 1.0));
        LET(float, brightness) = sqrt(dot(body*body,weights));
        LET(float, excess) = max(brightness-BODY_KNEE,0.0);
        LET(float, gain) = 1.0-BODY_FADE*excess/max(brightness,0.0001)*excess/(excess+BODY_ROLL);
        color = mix(1.0-body*gain, body*gain, PICK(dark, 1.0, 0.0));
    }
    return float4(color, coverage*tint.a);
}
END(snapshot)
#endif
