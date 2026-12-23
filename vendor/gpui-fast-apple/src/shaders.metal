// Modified by Longbridge for gpui-fast.
#include <metal_stdlib>
#include <simd/simd.h>

using namespace metal;

constant uint SIMPLE_PRIMITIVE_FLAG = 1u << 31;
// A gradient that fills its quad to the edges, without corners or a border.
constant uint PLAIN_GRADIENT_FLAG = 1u << 30;

float4 hsla_to_rgba(Hsla hsla);
float3 srgb_to_linear(float3 color);
float3 linear_to_srgb(float3 color);
float4 srgb_to_oklab(float4 color);
float4 oklab_to_srgb(float4 color);
float4 to_device_position_impl(float2 position,
                               constant Size_DevicePixels *viewport_size);
float4 to_device_position(float2 unit_vertex, Bounds_ScaledPixels bounds,
                          constant Size_DevicePixels *viewport_size);
float4 to_device_position_transformed(float2 unit_vertex, Bounds_ScaledPixels bounds,
                          TransformationMatrix transformation,
                          constant Size_DevicePixels *input_viewport_size);

float2 to_tile_position(float2 unit_vertex, AtlasTile tile,
                        constant Size_DevicePixels *atlas_size);
float4 distance_from_clip_rect_transformed(float2 unit_vertex, Bounds_ScaledPixels bounds,
                               Bounds_ScaledPixels clip_bounds, TransformationMatrix transformation);

struct ClippedVertex {
  float2 position;
  // The corner as a fraction of the original bounds.
  float2 unit_vertex;
};

ClippedVertex clip_to_mask(float2 unit_vertex, Bounds_ScaledPixels bounds,
                           Bounds_ScaledPixels mask);
float corner_dash_velocity(float dv1, float dv2);
float dash_alpha(float t, float period, float length, float dash_velocity,
                 float antialias_threshold);
float pick_corner_radius(float2 center_to_point, Corners_ScaledPixels corner_radii);
float quad_sdf(float2 point, Bounds_ScaledPixels bounds,
               Corners_ScaledPixels corner_radii);
float corner_exponent(float2 radius, float2 half_size);
float3 superellipse_corner(float2 point, float2 radius, float exponent);
float quad_sdf_impl(float2 point, float radius, float exponent);
float4 over(float4 below, float4 above);
float radians(float degrees);

struct PreparedBackground {
  float4 color0 [[flat]];
  float4 color1 [[flat]];
  // The cosine and sine of a gradient's angle, which every pixel shares.
  float2 direction [[flat]];
  uint tag [[flat]];
};

PreparedBackground prepare_background(Background background);
float dither_offset(float2 position);
float4 background_color(PreparedBackground prepared, Background background,
                        Bounds_ScaledPixels bounds, float2 position);
bool has_rounded_corners(Corners_ScaledPixels corner_radii);
bool has_border(Edges_ScaledPixels border_widths);
bool is_shaped(Quad quad);

struct QuadFragmentInput {
  uint quad_id [[flat]];
  float4 position [[position]];
  float4 border_color [[flat]];
  PreparedBackground background;
};

constant float4 CULLED_POSITION = float4(0., 0., 0., 1.);

float quad_depth(uint quad_id, float depth_scale) {
  return saturate(float(quad_id + 1u) * depth_scale);
}

// Opaque rectangles are drawn by the opaque pass instead of the quad pass.
bool is_opaque_rectangle(Quad quad) {
  return quad.background.tag == 0u && quad.background.solid.a >= 1.0 &&
         !has_rounded_corners(quad.corner_radii) &&
         !has_border(quad.border_widths);
}

vertex QuadFragmentInput quad_vertex(
    uint vertex_id [[vertex_id]], uint quad_id [[instance_id]],
    constant Quad *quads [[buffer(QuadInputIndex_Quads)]],
    constant Size_DevicePixels *viewport_size
    [[buffer(GlobalInputIndex_ViewportSize)]],
    constant float *depth_scale [[buffer(GlobalInputIndex_DepthScale)]]) {
  Quad quad = quads[quad_id];
  // A fast rounded-clip child draws opaque quads in its masked color pass.
  if (*depth_scale != 0.0 && is_opaque_rectangle(quad)) {
    QuadFragmentInput culled = {};
    culled.position = CULLED_POSITION;
    return culled;
  }

  float2 unit_vertex = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
  ClippedVertex clipped =
      clip_to_mask(unit_vertex, quad.bounds, quad.content_mask.bounds);
  float4 device_position =
      to_device_position_impl(clipped.position, viewport_size);
  device_position.z = quad_depth(quad_id, *depth_scale);
  float4 border_color = hsla_to_rgba(quad.border_color);
  bool simple = !is_shaped(quad) && quad.background.tag == 0u;
  PreparedBackground background = prepare_background(quad.background);

  // A pixel whose center lies on an edge is antialiased.
  float4 edges = float4(quad.bounds.origin.x, quad.bounds.origin.y,
                        quad.bounds.origin.x + quad.bounds.size.width,
                        quad.bounds.origin.y + quad.bounds.size.height);
  bool plain_gradient = !is_shaped(quad) && quad.background.tag == 1u &&
                        all(edges == floor(edges));

  return QuadFragmentInput{
      quad_id | (simple ? SIMPLE_PRIMITIVE_FLAG : 0u) |
          (plain_gradient ? PLAIN_GRADIENT_FLAG : 0u),
      device_position,
      border_color,
      background};
}

fragment float4 quad_fragment(QuadFragmentInput input [[stage_in]],
                              constant Quad *quads
                              [[buffer(QuadInputIndex_Quads)]]) {
  if ((input.quad_id & SIMPLE_PRIMITIVE_FLAG) != 0u) {
    return input.background.color0;
  }
  if ((input.quad_id & PLAIN_GRADIENT_FLAG) != 0u) {
    uint quad_id = input.quad_id & ~PLAIN_GRADIENT_FLAG;
    return background_color(input.background, quads[quad_id].background,
                            quads[quad_id].bounds, input.position.xy);
  }

  Quad quad = quads[input.quad_id];
  float4 background = background_color(input.background, quad.background,
                                       quad.bounds, input.position.xy);
  bool unrounded = !has_rounded_corners(quad.corner_radii);

  float2 size = float2(quad.bounds.size.width, quad.bounds.size.height);
  float2 half_size = size / 2.0;
  float2 point = input.position.xy - float2(quad.bounds.origin.x, quad.bounds.origin.y);
  float2 center_to_point = point - half_size;

  // Signed distance field threshold for inclusion of pixels. 0.5 is the
  // minimum distance between the center of the pixel and the edge.
  const float antialias_threshold = 0.5;

  // Radius of the nearest corner
  float corner_radius = pick_corner_radius(center_to_point, quad.corner_radii);
  float exponent = corner_exponent(float2(corner_radius, corner_radius), half_size);

  // Width of the nearest borders
  float2 border = float2(
    center_to_point.x < 0.0 ? quad.border_widths.left : quad.border_widths.right,
    center_to_point.y < 0.0 ? quad.border_widths.top : quad.border_widths.bottom
  );

  // 0-width borders are reduced so that `inner_sdf >= antialias_threshold`.
  // The purpose of this is to not draw antialiasing pixels in this case.
  float2 reduced_border = float2(
    border.x == 0.0 ? -antialias_threshold : border.x,
    border.y == 0.0 ? -antialias_threshold : border.y);

  // Vector from the corner of the quad bounds to the point, after mirroring
  // the point into the bottom right quadrant. Both components are <= 0.
  float2 corner_to_point = fabs(center_to_point) - half_size;

  // Vector from the point to the center of the corner profile, also
  // mirrored into bottom right quadrant.
  float2 corner_center_to_point = corner_to_point + corner_radius;

  // Whether the nearest point on the border is rounded
  bool is_near_rounded_corner =
    corner_center_to_point.x >= 0.0 &&
    corner_center_to_point.y >= 0.0;

  // Vector from straight border inner corner to point.
  //
  // 0-width borders are turned into width -1 so that inner_sdf is > 1.0 near
  // the border. Without this, antialiasing pixels would be drawn.
  float2 straight_border_inner_corner_to_point = corner_to_point + reduced_border;

  // Whether the point is beyond the inner edge of the straight border
  bool is_beyond_inner_straight_border =
    straight_border_inner_corner_to_point.x > 0.0 ||
    straight_border_inner_corner_to_point.y > 0.0;


  // Whether the point is far enough inside the quad, such that the pixels are
  // not affected by the straight border.
  bool is_within_inner_straight_border =
    straight_border_inner_corner_to_point.x < -antialias_threshold &&
    straight_border_inner_corner_to_point.y < -antialias_threshold;

  // Fast path for points that must be part of the background
  if (is_within_inner_straight_border && !is_near_rounded_corner) {
    return background;
  }

  // Signed distance of the point to the outside edge of the quad's border
  float outer_sdf = quad_sdf_impl(corner_center_to_point, corner_radius, exponent);

  // Approximate signed distance of the point to the inside edge of the quad's
  // border. It is negative outside this edge (within the border), and
  // positive inside.
  //
  // This is not always an accurate signed distance:
  // * The rounded portions with varying border width use a superellipse with inset axes.
  // * When it is quickly known to be outside the edge, -1.0 is used.
  float inner_sdf = 0.0;
  if (corner_center_to_point.x <= 0.0 || corner_center_to_point.y <= 0.0) {
    // Fast paths for straight borders
    inner_sdf = -max(straight_border_inner_corner_to_point.x,
                     straight_border_inner_corner_to_point.y);
  } else if (is_beyond_inner_straight_border) {
    // Fast path for points that must be outside the inner edge
    inner_sdf = -1.0;
  } else if (reduced_border.x == reduced_border.y) {
    // Offset the outer edge for a uniform border.
    inner_sdf = -(outer_sdf + reduced_border.x);
  } else {
    float2 inner_radii = max(float2(1e-6, 1e-6), float2(corner_radius) - reduced_border);
    inner_sdf = -superellipse_corner(corner_center_to_point, inner_radii, exponent).x;
  }

  // Negative when inside the border
  float border_sdf = max(inner_sdf, outer_sdf);

  float4 color = background;
  if (border_sdf < antialias_threshold) {
    float4 border_color = input.border_color;

    // Dashed border logic when border_style == 1
    if (quad.border_style == 1) {
      // Position along the perimeter in "dash space", where each dash
      // period has length 1
      float t = 0.0;

      // Total number of dash periods, so that the dash spacing can be
      // adjusted to evenly divide it
      float max_t = 0.0;

      // Border width is proportional to dash size. This is the behavior
      // used by browsers, but also avoids dashes from different segments
      // overlapping when dash size is smaller than the border width.
      //
      // Dash pattern: (2 * border width) dash, (1 * border width) gap
      const float dash_length_per_width = 2.0;
      const float dash_gap_per_width = 1.0;
      const float dash_period_per_width = dash_length_per_width + dash_gap_per_width;

      // Since the dash size is determined by border width, the density of
      // dashes varies. Multiplying a pixel distance by this returns a
      // position in dash space - it has units (dash period / pixels). So
      // a dash velocity of (1 / 10) is 1 dash every 10 pixels.
      float dash_velocity = 0.0;

      // Dividing this by the border width gives the dash velocity
      const float dv_numerator = 1.0 / dash_period_per_width;

      if (unrounded) {
        // When corners aren't rounded, the dashes are separately laid
        // out on each straight line, rather than around the whole
        // perimeter. This way each line starts and ends with a dash.
        bool is_horizontal = corner_center_to_point.x < corner_center_to_point.y;

        // Choosing the right border width for dashed borders.
        // TODO: A better solution exists taking a look at the whole file.
        // this does not fix single dashed borders at the corners
        float2 dashed_border = float2(
        fmax(quad.border_widths.bottom, quad.border_widths.top),
        fmax(quad.border_widths.right, quad.border_widths.left));

        float border_width = is_horizontal ? dashed_border.x : dashed_border.y;
        dash_velocity = dv_numerator / border_width;
        t = is_horizontal ? point.x : point.y;
        t *= dash_velocity;
        max_t = is_horizontal ? size.x : size.y;
        max_t *= dash_velocity;
      } else {
        // When corners are rounded, the dashes are laid out clockwise
        // around the whole perimeter.

        float r_tr = quad.corner_radii.top_right;
        float r_br = quad.corner_radii.bottom_right;
        float r_bl = quad.corner_radii.bottom_left;
        float r_tl = quad.corner_radii.top_left;

        float w_t = quad.border_widths.top;
        float w_r = quad.border_widths.right;
        float w_b = quad.border_widths.bottom;
        float w_l = quad.border_widths.left;

        // Straight side dash velocities
        float dv_t = w_t <= 0.0 ? 0.0 : dv_numerator / w_t;
        float dv_r = w_r <= 0.0 ? 0.0 : dv_numerator / w_r;
        float dv_b = w_b <= 0.0 ? 0.0 : dv_numerator / w_b;
        float dv_l = w_l <= 0.0 ? 0.0 : dv_numerator / w_l;

        // Straight side lengths in dash space
        float s_t = (size.x - r_tl - r_tr) * dv_t;
        float s_r = (size.y - r_tr - r_br) * dv_r;
        float s_b = (size.x - r_br - r_bl) * dv_b;
        float s_l = (size.y - r_bl - r_tl) * dv_l;

        float corner_dash_velocity_tr = corner_dash_velocity(dv_t, dv_r);
        float corner_dash_velocity_br = corner_dash_velocity(dv_b, dv_r);
        float corner_dash_velocity_bl = corner_dash_velocity(dv_b, dv_l);
        float corner_dash_velocity_tl = corner_dash_velocity(dv_t, dv_l);

        // Corner lengths in dash space
        float c_tr = r_tr * (M_PI_F / 2.0) * corner_dash_velocity_tr;
        float c_br = r_br * (M_PI_F / 2.0) * corner_dash_velocity_br;
        float c_bl = r_bl * (M_PI_F / 2.0) * corner_dash_velocity_bl;
        float c_tl = r_tl * (M_PI_F / 2.0) * corner_dash_velocity_tl;

        // Cumulative dash space upto each segment
        float upto_tr = s_t;
        float upto_r = upto_tr + c_tr;
        float upto_br = upto_r + s_r;
        float upto_b = upto_br + c_br;
        float upto_bl = upto_b + s_b;
        float upto_l = upto_bl + c_bl;
        float upto_tl = upto_l + s_l;
        max_t = upto_tl + c_tl;

        if (is_near_rounded_corner) {
          float radians = atan2(corner_center_to_point.y, corner_center_to_point.x);
          float corner_t = radians * corner_radius;

          if (center_to_point.x >= 0.0) {
            if (center_to_point.y < 0.0) {
              dash_velocity = corner_dash_velocity_tr;
              // Subtracted because radians is pi/2 to 0 when
              // going clockwise around the top right corner,
              // since the y axis has been flipped
              t = upto_r - corner_t * dash_velocity;
            } else {
              dash_velocity = corner_dash_velocity_br;
              // Added because radians is 0 to pi/2 when going
              // clockwise around the bottom-right corner
              t = upto_br + corner_t * dash_velocity;
            }
          } else {
            if (center_to_point.y >= 0.0) {
              dash_velocity = corner_dash_velocity_bl;
              // Subtracted because radians is pi/1 to 0 when
              // going clockwise around the bottom-left corner,
              // since the x axis has been flipped
              t = upto_l - corner_t * dash_velocity;
            } else {
              dash_velocity = corner_dash_velocity_tl;
              // Added because radians is 0 to pi/2 when going
              // clockwise around the top-left corner, since both
              // axis were flipped
              t = upto_tl + corner_t * dash_velocity;
            }
          }
        } else {
          // Straight borders
          bool is_horizontal = corner_center_to_point.x < corner_center_to_point.y;
          if (is_horizontal) {
            if (center_to_point.y < 0.0) {
              dash_velocity = dv_t;
              t = (point.x - r_tl) * dash_velocity;
            } else {
              dash_velocity = dv_b;
              t = upto_bl - (point.x - r_bl) * dash_velocity;
            }
          } else {
            if (center_to_point.x < 0.0) {
              dash_velocity = dv_l;
              t = upto_tl - (point.y - r_tl) * dash_velocity;
            } else {
              dash_velocity = dv_r;
              t = upto_r + (point.y - r_tr) * dash_velocity;
            }
          }
        }
      }

      float dash_length = dash_length_per_width / dash_period_per_width;
      float desired_dash_gap = dash_gap_per_width / dash_period_per_width;

      // Straight borders should start and end with a dash, so max_t is
      // reduced to cause this.
      max_t -= unrounded ? dash_length : 0.0;
      if (max_t >= 1.0) {
        // Adjust dash gap to evenly divide max_t
        float dash_count = floor(max_t);
        float dash_period = max_t / dash_count;
        border_color.a *= dash_alpha(t, dash_period, dash_length, dash_velocity,
                                     antialias_threshold);
      } else if (unrounded) {
        // When there isn't enough space for the full gap between the
        // two start / end dashes of a straight border, reduce gap to
        // make them fit.
        float dash_gap = max_t - dash_length;
        if (dash_gap > 0.0) {
          float dash_period = dash_length + dash_gap;
          border_color.a *= dash_alpha(t, dash_period, dash_length, dash_velocity,
                                       antialias_threshold);
        }
      }
    }

    border_color.a *= saturate(antialias_threshold - inner_sdf);
    color = over(background, border_color);
  }

  return color * float4(1.0, 1.0, 1.0, saturate(antialias_threshold - outer_sdf));
}

// Returns the dash velocity of a corner given the dash velocity of the two
// sides, by returning the slower velocity (larger dashes).
//
// Since 0 is used for dash velocity when the border width is 0 (instead of
// +inf), this returns the other dash velocity in that case.
//
// An alternative to this might be to appropriately interpolate the dash
// velocity around the corner, but that seems overcomplicated.
float corner_dash_velocity(float dv1, float dv2) {
  if (dv1 == 0.0) {
    return dv2;
  } else if (dv2 == 0.0) {
    return dv1;
  } else {
    return min(dv1, dv2);
  }
}

// Returns alpha used to render antialiased dashes.
// `t` is within the dash when `fmod(t, period) < length`.
float dash_alpha(
    float t, float period, float length, float dash_velocity,
    float antialias_threshold) {
  float half_period = period / 2.0;
  float half_length = length / 2.0;
  // Value in [-half_period, half_period]
  // The dash is in [-half_length, half_length]
  float centered = fmod(t + half_period - half_length, period) - half_period;
  // Signed distance for the dash, negative values are inside the dash
  float signed_distance = abs(centered) - half_length;
  // Antialiased alpha based on the signed distance
  return saturate(antialias_threshold - signed_distance / dash_velocity);
}

struct OpaqueQuadFragmentInput {
  float4 position [[position]];
  float4 color [[flat]];
};

vertex OpaqueQuadFragmentInput opaque_quad_vertex(
    uint vertex_id [[vertex_id]], uint instance_id [[instance_id]],
    constant Quad *quads [[buffer(QuadInputIndex_Quads)]],
    constant uint *quad_count [[buffer(QuadInputIndex_QuadCount)]],
    constant Size_DevicePixels *viewport_size
    [[buffer(GlobalInputIndex_ViewportSize)]],
    constant float *depth_scale [[buffer(GlobalInputIndex_DepthScale)]]) {
  uint quad_id = *quad_count - 1u - instance_id;
  Quad quad = quads[quad_id];
  if (!is_opaque_rectangle(quad)) {
    return OpaqueQuadFragmentInput{CULLED_POSITION, float4(0.)};
  }

  float2 unit_vertex = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
  ClippedVertex clipped =
      clip_to_mask(unit_vertex, quad.bounds, quad.content_mask.bounds);
  float4 device_position =
      to_device_position_impl(clipped.position, viewport_size);
  device_position.z = quad_depth(quad_id, *depth_scale);
  return OpaqueQuadFragmentInput{device_position,
                                 hsla_to_rgba(quad.background.solid)};
}

fragment float4 opaque_quad_fragment(OpaqueQuadFragmentInput input
                                     [[stage_in]]) {
  return input.color;
}

struct PreparedBlurredRoundedRect {
  float4 shape;
  float4 r1;
  float4 exponent;
  float4 scale;
};

struct ShadowFragmentInput {
  float4 position [[position]];
  float4 color [[flat]];
  uint shadow_id [[flat]];
  float4 blur_shape [[flat]];
  float4 blur_r1 [[flat]];
  float4 blur_exponent [[flat]];
  float4 blur_scale [[flat]];
};

float erf7(float x) {
  x = clamp(x, -10., 10.) * (2. / sqrt(M_PI_F));
  float xx = x * x;
  x = x + (0.24295 + (0.03395 + 0.0104 * xx) * xx) * (x * xx);
  return x / sqrt(1. + x * x);
}

// Raph Levien's blurred rounded rectangle approximation, whose blur s is sigma * sqrt(2):
// https://raphlinus.github.io/graphics/2020/04/21/blurred-rounded-rects.html
PreparedBlurredRoundedRect prepare_blurred_rounded_rect(float2 size, Corners_ScaledPixels corner_radii, float sigma) {
  float s = max(sigma * sqrt(2.), 1e-6);
  float s_inv = 1. / s;
  float min_edge = min(size.x, size.y);
  float r_max = 0.5 * min_edge;
  float4 radii = float4(corner_radii.top_left, corner_radii.top_right,
                        corner_radii.bottom_right, corner_radii.bottom_left);
  float4 r0 = min(sqrt(radii * radii + 1.15 * 1.15 * s * s), r_max);
  float4 r1 = min(sqrt(radii * radii + 4. * s * s), r_max);

  float2 half_extent = 0.5 * s_inv * size;
  float delta = 1.25 * s * (exp(-half_extent.x * half_extent.x) - exp(-half_extent.y * half_extent.y));
  float2 adjusted_size = float2(size.x + min(delta, 0.), size.y - max(delta, 0.));
  float4 peak = s_inv * 0.5 * (max(adjusted_size.x, adjusted_size.y) - 0.5 * radii);

  PreparedBlurredRoundedRect output;
  output.shape = float4(0.5 * adjusted_size, s_inv, min_edge);
  output.r1 = r1;
  float4 base = float4(
      corner_exponent(radii.xx, size * 0.5),
      corner_exponent(radii.yy, size * 0.5),
      corner_exponent(radii.zz, size * 0.5),
      corner_exponent(radii.ww, size * 0.5));
  output.exponent = base + 2.0 * (r1 / r0 - 1.0);
  output.scale = 0.5 * float4(erf7(peak.x), erf7(peak.y), erf7(peak.z), erf7(peak.w));
  return output;
}

float pick_corner(float2 center_to_point, float4 values) {
  Corners_ScaledPixels corners = {values.x, values.y, values.z, values.w};
  return pick_corner_radius(center_to_point, corners);
}

float blurred_rounded_rect(float2 center_to_point, PreparedBlurredRoundedRect prepared) {
  float r1 = pick_corner(center_to_point, prepared.r1);
  float exponent = pick_corner(center_to_point, prepared.exponent);
  float scale = pick_corner(center_to_point, prepared.scale);
  float s_inv = prepared.shape.z;
  float min_edge = prepared.shape.w;

  float2 p0 = abs(center_to_point) - (prepared.shape.xy - r1);
  float2 p1 = max(p0, 0.);
  float d_pos;
  if (p1.x > 0. && p1.y > 0.) {
    d_pos = pow(pow(p1.x, exponent) + pow(p1.y, exponent), 1. / exponent);
  } else {
    d_pos = p1.x + p1.y;
  }

  float d_neg = min(max(p0.x, p0.y), 0.);
  float d = d_pos + d_neg - r1;
  return scale * (erf7(s_inv * (min_edge + d)) - erf7(s_inv * d));
}

vertex ShadowFragmentInput shadow_vertex(
    uint vertex_id [[vertex_id]], uint shadow_id [[instance_id]],
    constant Shadow *shadows [[buffer(ShadowInputIndex_Shadows)]],
    constant Size_DevicePixels *viewport_size
    [[buffer(GlobalInputIndex_ViewportSize)]]) {
  float2 unit_vertex = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
  Shadow shadow = shadows[shadow_id];

  ClippedVertex clipped =
      clip_to_mask(unit_vertex, shadow.bounds, shadow.content_mask.bounds);
  float4 device_position =
      to_device_position_impl(clipped.position, viewport_size);
  float4 color = hsla_to_rgba(shadow.color);
  PreparedBlurredRoundedRect blur = prepare_blurred_rounded_rect(
      float2(shadow.shape_bounds.size.width, shadow.shape_bounds.size.height),
      shadow.shape_corner_radii, shadow.blur_radius);

  return ShadowFragmentInput{
      device_position,
      color,
      shadow_id,
      blur.shape,
      blur.r1,
      blur.exponent,
      blur.scale};
}

fragment float4 shadow_fragment(ShadowFragmentInput input [[stage_in]],
                                constant Shadow *shadows
                                [[buffer(ShadowInputIndex_Shadows)]]) {
  Shadow shadow = shadows[input.shadow_id];

  float alpha;
  if (shadow.blur_radius == 0.) {
    float distance = quad_sdf(input.position.xy, shadow.shape_bounds,
                              shadow.shape_corner_radii);
    alpha = saturate(0.5 - distance);
  } else {
    float2 origin = float2(shadow.shape_bounds.origin.x, shadow.shape_bounds.origin.y);
    float2 size = float2(shadow.shape_bounds.size.width, shadow.shape_bounds.size.height);
    float2 center = origin + size / 2.;
    PreparedBlurredRoundedRect blur = {input.blur_shape, input.blur_r1,
                                       input.blur_exponent, input.blur_scale};
    alpha = blurred_rounded_rect(input.position.xy - center, blur);
  }

  if (shadow.inset != 0u) {
    // The inset shadow is the complement of the (blurred) hole rect, clipped to the element.
    // `saturate(0.5 - d)` gives a 1-pixel antialiased edge: d <= -0.5 -> 1, d >= 0.5 -> 0.
    alpha = 1. - alpha;
    float element_distance =
        quad_sdf(input.position.xy, shadow.bounds, shadow.corner_radii);
    alpha *= saturate(0.5 - element_distance);
  }

  return input.color * float4(1., 1., 1., alpha);
}

struct UnderlineFragmentInput {
  float4 position [[position]];
  float4 color [[flat]];
  uint underline_id [[flat]];
};

vertex UnderlineFragmentInput underline_vertex(
    uint vertex_id [[vertex_id]], uint underline_id [[instance_id]],
    constant Underline *underlines [[buffer(UnderlineInputIndex_Underlines)]],
    constant Size_DevicePixels *viewport_size
    [[buffer(GlobalInputIndex_ViewportSize)]]) {
  float2 unit_vertex = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
  Underline underline = underlines[underline_id];
  ClippedVertex clipped = clip_to_mask(unit_vertex, underline.bounds,
                                       underline.content_mask.bounds);
  float4 device_position =
      to_device_position_impl(clipped.position, viewport_size);
  float4 color = hsla_to_rgba(underline.color);
  return UnderlineFragmentInput{
      device_position,
      color,
      underline_id | (underline.wavy == 0u ? SIMPLE_PRIMITIVE_FLAG : 0u)};
}

fragment float4 underline_fragment(UnderlineFragmentInput input [[stage_in]],
                                   constant Underline *underlines
                                   [[buffer(UnderlineInputIndex_Underlines)]]) {
  const float WAVE_FREQUENCY = 2.0;
  const float WAVE_HEIGHT_RATIO = 0.8;

  if ((input.underline_id & SIMPLE_PRIMITIVE_FLAG) != 0u) {
    return input.color;
  }

  Underline underline = underlines[input.underline_id];
  float half_thickness = underline.thickness * 0.5;
  float2 origin =
      float2(underline.bounds.origin.x, underline.bounds.origin.y);

  float2 st = ((input.position.xy - origin) / underline.bounds.size.height) -
              float2(0., 0.5);
  float frequency = (M_PI_F * WAVE_FREQUENCY * underline.thickness) / underline.bounds.size.height;
  float amplitude = (underline.thickness * WAVE_HEIGHT_RATIO) / underline.bounds.size.height;

  float sine = sin(st.x * frequency) * amplitude;
  float dSine = cos(st.x * frequency) * amplitude * frequency;
  float distance = (st.y - sine) / sqrt(1. + dSine * dSine);
  float distance_in_pixels = distance * underline.bounds.size.height;
  float distance_from_top_border = distance_in_pixels - half_thickness;
  float distance_from_bottom_border = distance_in_pixels + half_thickness;
  float alpha = saturate(
      0.5 - max(-distance_from_bottom_border, distance_from_top_border));
  return input.color * float4(1., 1., 1., alpha);
}

struct MonochromeSpriteFragmentInput {
  float4 position [[position]];
  float2 tile_position;
  float4 color [[flat]];
  float4 clip_distance;
};

vertex MonochromeSpriteFragmentInput monochrome_sprite_vertex(
    uint vertex_id [[vertex_id]], uint sprite_id [[instance_id]],
    constant MonochromeSprite *sprites [[buffer(SpriteInputIndex_Sprites)]],
    constant Size_DevicePixels *viewport_size
    [[buffer(GlobalInputIndex_ViewportSize)]],
    constant Size_DevicePixels *atlas_size
    [[buffer(SpriteInputIndex_AtlasTextureSize)]]) {
  float2 unit_vertex = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
  MonochromeSprite sprite = sprites[sprite_id];
  float4 device_position =
      to_device_position_transformed(unit_vertex, sprite.bounds, sprite.transformation, viewport_size);
  float4 clip_distance = distance_from_clip_rect_transformed(unit_vertex, sprite.bounds,
                                                 sprite.content_mask.bounds, sprite.transformation);
  float2 tile_position = to_tile_position(unit_vertex, sprite.tile, atlas_size);
  float4 color = hsla_to_rgba(sprite.color);
  return MonochromeSpriteFragmentInput{
      device_position,
      tile_position,
      color,
      {clip_distance.x, clip_distance.y, clip_distance.z, clip_distance.w}};
}

fragment float4 monochrome_sprite_fragment(
    MonochromeSpriteFragmentInput input [[stage_in]],
    constant MonochromeSprite *sprites [[buffer(SpriteInputIndex_Sprites)]],
    texture2d<float> atlas_texture [[texture(SpriteInputIndex_AtlasTexture)]]) {
  if (any(input.clip_distance < float4(0.0))) {
    return float4(0.0);
  }

  constexpr sampler atlas_texture_sampler(mag_filter::linear,
                                          min_filter::linear);
  float4 sample =
      atlas_texture.sample(atlas_texture_sampler, input.tile_position);
  float4 color = input.color;
  color.a *= sample.a;
  return color;
}

struct PolychromeSpriteFragmentInput {
  float4 position [[position]];
  float2 tile_position;
  float4 tile_centers [[flat]];
  uint sprite_id [[flat]];
  float opacity [[flat]];
};

vertex PolychromeSpriteFragmentInput polychrome_sprite_vertex(
    uint vertex_id [[vertex_id]], uint sprite_id [[instance_id]],
    constant PolychromeSprite *sprites [[buffer(SpriteInputIndex_Sprites)]],
    constant Size_DevicePixels *viewport_size
    [[buffer(GlobalInputIndex_ViewportSize)]],
    constant Size_DevicePixels *atlas_size
    [[buffer(SpriteInputIndex_AtlasTextureSize)]]) {
  float2 unit_vertex = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
  PolychromeSprite sprite = sprites[sprite_id];
  ClippedVertex clipped =
      clip_to_mask(unit_vertex, sprite.bounds, sprite.content_mask.bounds);
  float4 device_position =
      to_device_position_impl(clipped.position, viewport_size);
  float2 tile_origin = float2(sprite.tile.bounds.origin.x, sprite.tile.bounds.origin.y);
  float2 tile_size = float2(sprite.tile.bounds.size.width, sprite.tile.bounds.size.height);
  float2 tile_position = tile_origin + clipped.unit_vertex * tile_size;
  float4 tile_centers = float4(tile_origin + 0.5, tile_origin + tile_size - 0.5);
  bool simple =
      !has_rounded_corners(sprite.corner_radii) && sprite.grayscale == 0u;
  return PolychromeSpriteFragmentInput{
      device_position,
      tile_position,
      tile_centers,
      sprite_id | (simple ? SIMPLE_PRIMITIVE_FLAG : 0u),
      sprite.opacity};
}

fragment float4 polychrome_sprite_fragment(
    PolychromeSpriteFragmentInput input [[stage_in]],
    constant PolychromeSprite *sprites [[buffer(SpriteInputIndex_Sprites)]],
    texture2d<float> atlas_texture [[texture(SpriteInputIndex_AtlasTexture)]]) {
  constexpr sampler atlas_texture_sampler(mag_filter::linear,
                                          min_filter::linear, coord::pixel);
  // Keep the bilinear footprint inside the atlas allocation.
  float2 tile_position = clamp(input.tile_position, input.tile_centers.xy, input.tile_centers.zw);
  float4 color = atlas_texture.sample(atlas_texture_sampler, tile_position);
  if ((input.sprite_id & SIMPLE_PRIMITIVE_FLAG) != 0u) {
    return float4(color.rgb, color.a * input.opacity);
  }

  PolychromeSprite sprite = sprites[input.sprite_id];
  if (sprite.grayscale) {
    float grayscale = 0.2126 * color.r + 0.7152 * color.g + 0.0722 * color.b;
    color.r = grayscale;
    color.g = grayscale;
    color.b = grayscale;
  }
  float distance =
      quad_sdf(input.position.xy, sprite.bounds, sprite.corner_radii);
  color.a *= input.opacity * saturate(0.5 - distance);
  return color;
}

struct PathTileFragmentInput {
  float4 position [[position]];
  uint tile_id [[flat]];
  float4 curve_box [[flat]];
  PreparedBackground background;
};

vertex PathTileFragmentInput path_tile_vertex(
    uint vertex_id [[vertex_id]], uint tile_id [[instance_id]],
    constant PathTile *tiles [[buffer(PathTileInputIndex_Tiles)]],
    constant PathPaint *paints [[buffer(PathTileInputIndex_Paints)]],
    constant Size_DevicePixels *viewport_size
    [[buffer(GlobalInputIndex_ViewportSize)]]) {
  PathTile tile = tiles[tile_id];
  PathPaint paint = paints[tile.paint];

  float2 mask_top_left = float2(paint.content_mask.bounds.origin.x,
                                paint.content_mask.bounds.origin.y);
  float2 mask_bottom_right =
      mask_top_left + float2(paint.content_mask.bounds.size.width,
                             paint.content_mask.bounds.size.height);
  float2 top_left = clamp(float2(tile.top_left.x, tile.top_left.y),
                          mask_top_left, mask_bottom_right);
  float2 bottom_right = clamp(float2(tile.bottom_right.x, tile.bottom_right.y),
                              top_left, mask_bottom_right);
  float2 position =
      float2((vertex_id & 1u) != 0u ? bottom_right.x : top_left.x,
             (vertex_id & 2u) != 0u ? bottom_right.y : top_left.y);

  return PathTileFragmentInput{
      to_device_position_impl(position, viewport_size),
      tile_id,
      float4(tile.curves_top_left.x, tile.curves_top_left.y,
             tile.curves_bottom_right.x, tile.curves_bottom_right.y),
      prepare_background(paint.color)};
}

// Solves a*t^2 + b*t + c = 0 for the root in [0, 1] on a monotone piece.
float monotone_quadratic_root(float a, float b, float c, float direction) {
  float discriminant = max(b * b - 4.0 * a * c, 0.0);
  float denominator = b + direction * sqrt(discriminant);
  if (denominator == 0.0) {
    return 0.0;
  }
  return saturate(-2.0 * c / denominator);
}

// Coverage estimate adapted from https://github.com/EricLengyel/Slug/blob/be3c13eb7d63f9e8aa5c583e42d92c374cb91d98/SlugPixelShader.hlsl
// Copyright (c) 2017 Eric Lengyel.
// Licensed under the MIT license.

// Accumulates the curve's winding along the pixel's leftward and upward rays.
// Like Slug, a crossing within half a pixel of the center counts fractionally.
void add_curve_winding(PathCurve curve, float2 center, thread float2 &winding,
                       thread float2 &weight) {
  float2 p0 = float2(curve.p0.x, curve.p0.y);
  float2 p1 = float2(curve.p1.x, curve.p1.y);
  float2 a = float2(curve.a.x, curve.a.y);
  float2 b = float2(curve.b.x, curve.b.y);
  float min_x = min(p0.x, p1.x);
  float max_x = max(p0.x, p1.x);

  if (p0.y <= center.y && center.y < p1.y) {
    if (max_x <= center.x - 0.5) {
      winding.x += curve.sign;
    } else {
      float t = monotone_quadratic_root(a.y, b.y, p0.y - center.y, 1.0);
      float x = (a.x * t + b.x) * t + p0.x;
      float distance = center.x - x;
      winding.x += curve.sign * saturate(distance + 0.5);
      weight.x = max(weight.x, saturate(1.0 - 2.0 * abs(distance)));
    }
  }

  if (min_x <= center.x && center.x < max_x) {
    float direction = p1.x > p0.x ? 1.0 : -1.0;
    if (p1.y <= center.y - 0.5) {
      winding.y -= curve.sign * direction;
    } else if (p0.y < center.y + 0.5) {
      float t = monotone_quadratic_root(a.x, b.x, p0.x - center.x, direction);
      float y = (a.y * t + b.y) * t + p0.y;
      float distance = center.y - y;
      winding.y -= curve.sign * direction * saturate(distance + 0.5);
      weight.y = max(weight.y, saturate(1.0 - 2.0 * abs(distance)));
    }
  }
}

// The backdrop gives the unlisted curves' winding along a leftward ray from
// the tile's reference corner. We need it at the current pixel, along both
// leftward and upward rays. Because paths are closed, chains of unlisted
// curves can only begin or end where a listed curve does. So, we can compute
// the winding at the current pixel by correcting the backdrop for each listed
// endpoint between its ray and the pixel.
void correct_for_endpoint(float2 endpoint, float step, float2 reference,
                          float2 center, thread float2 &winding) {
  if (endpoint.x <= reference.x) {
    winding.x -= step * (float(endpoint.y <= center.y) -
                         float(endpoint.y <= reference.y));
  }
  if (endpoint.y <= reference.y && endpoint.x <= center.x) {
    winding.y += step;
  }
}

fragment float4 path_tile_fragment(
    PathTileFragmentInput input [[stage_in]],
    constant PathTile *tiles [[buffer(PathTileInputIndex_Tiles)]],
    constant PathCurve *curves [[buffer(PathTileInputIndex_Curves)]],
    constant PathPaint *paints [[buffer(PathTileInputIndex_Paints)]]) {
  float2 center = floor(input.position.xy) + 0.5;
  if (input.background.tag == 0u &&
      (any(center < input.curve_box.xy) || any(center > input.curve_box.zw))) {
    return input.background.color0;
  }
  PathTile tile = tiles[input.tile_id];
  PathPaint paint = paints[tile.paint];
  float2 reference = float2(tile.reference.x, tile.reference.y);

  float2 winding = float2(float(tile.backdrop));
  float2 weight = float2(0.0);
  for (uint i = 0u; i < tile.curve_count; i++) {
    PathCurve curve = curves[tile.curve_start + i];
    float2 p0 = float2(curve.p0.x, curve.p0.y);
    float2 p1 = float2(curve.p1.x, curve.p1.y);
    if (min(p0.x, p1.x) >= center.x + 0.5) {
      break;
    }
    if (p0.y < center.y + 0.5) {
      add_curve_winding(curve, center, winding, weight);
      correct_for_endpoint(p0, curve.sign, reference, center, winding);
      correct_for_endpoint(p1, -curve.sign, reference, center, winding);
    }
  }

  // Weight the winding computed by each ray by its nearest crossing's distance
  // from the pixel center, using Slug's technique.
  float coverage =
      max(abs(dot(winding, weight)) / max(weight.x + weight.y, 1.0 / 65536.0),
          min(abs(winding.x), abs(winding.y)));
  coverage = paint.even_odd != 0u
                 ? 1.0 - abs(1.0 - fract(coverage * 0.5) * 2.0)
                 : saturate(coverage);

  if (coverage == 0.0) {
    return float4(0.0);
  }

  float4 color = background_color(input.background, paint.color,
                                  paint.bounds, input.position.xy);
  return float4(color.rgb, color.a * coverage);
}

struct SurfaceVertexOutput {
  float4 position [[position]];
  float2 texture_position;
};

struct SurfaceFragmentInput {
  float4 position [[position]];
  float2 texture_position;
};

vertex SurfaceVertexOutput surface_vertex(
    uint vertex_id [[vertex_id]], uint surface_id [[instance_id]],
    constant SurfaceBounds *surfaces [[buffer(SurfaceInputIndex_Surfaces)]],
    constant Size_DevicePixels *viewport_size
    [[buffer(GlobalInputIndex_ViewportSize)]],
    constant Size_DevicePixels *texture_size
    [[buffer(SurfaceInputIndex_TextureSize)]]) {
  float2 unit_vertex = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
  SurfaceBounds surface = surfaces[surface_id];
  ClippedVertex clipped =
      clip_to_mask(unit_vertex, surface.bounds, surface.content_mask.bounds);
  float4 device_position =
      to_device_position_impl(clipped.position, viewport_size);
  // We are going to copy the whole texture, so the texture position corresponds
  // to the vertex's position within the unclipped surface bounds.
  float2 texture_position = clipped.unit_vertex;
  return SurfaceVertexOutput{
      device_position,
      texture_position};
}

fragment float4 surface_fragment(SurfaceFragmentInput input [[stage_in]],
                                 texture2d<float> y_texture
                                 [[texture(SurfaceInputIndex_YTexture)]],
                                 texture2d<float> cb_cr_texture
                                 [[texture(SurfaceInputIndex_CbCrTexture)]]) {
  constexpr sampler texture_sampler(mag_filter::linear, min_filter::linear);
  const float4x4 ycbcrToRGBTransform =
      float4x4(float4(+1.0000f, +1.0000f, +1.0000f, +0.0000f),
               float4(+0.0000f, -0.3441f, +1.7720f, +0.0000f),
               float4(+1.4020f, -0.7141f, +0.0000f, +0.0000f),
               float4(-0.7010f, +0.5291f, -0.8860f, +1.0000f));
  float4 ycbcr = float4(
      y_texture.sample(texture_sampler, input.texture_position).r,
      cb_cr_texture.sample(texture_sampler, input.texture_position).rg, 1.0);

  return ycbcrToRGBTransform * ycbcr;
}

struct NativeViewVertexOutput {
  float4 position [[position]];
};

vertex NativeViewVertexOutput native_view_vertex(
    uint vertex_id [[vertex_id]], uint native_view_id [[instance_id]],
    constant SurfaceBounds *native_views [[buffer(SurfaceInputIndex_Surfaces)]],
    constant Size_DevicePixels *viewport_size
    [[buffer(GlobalInputIndex_ViewportSize)]]) {
  float2 unit_vertex = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
  SurfaceBounds native_view = native_views[native_view_id];
  ClippedVertex clipped = clip_to_mask(unit_vertex, native_view.bounds,
                                       native_view.content_mask.bounds);
  return NativeViewVertexOutput{
      to_device_position_impl(clipped.position, viewport_size)};
}

// The fast destination-out pipeline erases covered pixels beneath the view.
fragment float4 native_view_fragment(NativeViewVertexOutput input [[stage_in]]) {
  return float4(0., 0., 0., 1.);
}

float4 hsla_to_rgba(Hsla hsla) {
  float h = hsla.h * 6.0; // Now, it's an angle but scaled in [0, 6) range
  float s = hsla.s;
  float l = hsla.l;
  float a = hsla.a;

  float c = (1.0 - fabs(2.0 * l - 1.0)) * s;
  float x = c * (1.0 - fabs(fmod(h, 2.0) - 1.0));
  float m = l - c / 2.0;

  float r = 0.0;
  float g = 0.0;
  float b = 0.0;

  if (h >= 0.0 && h < 1.0) {
    r = c;
    g = x;
    b = 0.0;
  } else if (h >= 1.0 && h < 2.0) {
    r = x;
    g = c;
    b = 0.0;
  } else if (h >= 2.0 && h < 3.0) {
    r = 0.0;
    g = c;
    b = x;
  } else if (h >= 3.0 && h < 4.0) {
    r = 0.0;
    g = x;
    b = c;
  } else if (h >= 4.0 && h < 5.0) {
    r = x;
    g = 0.0;
    b = c;
  } else {
    r = c;
    g = 0.0;
    b = x;
  }

  float4 rgba;
  rgba.x = (r + m);
  rgba.y = (g + m);
  rgba.z = (b + m);
  rgba.w = a;
  return rgba;
}

float3 srgb_to_linear(float3 color) {
  return pow(color, float3(2.2));
}

float3 linear_to_srgb(float3 color) {
  return pow(color, float3(1.0 / 2.2));
}

// Converts a sRGB color to the Oklab color space.
// Reference: https://bottosson.github.io/posts/oklab/#converting-from-linear-srgb-to-oklab
float4 srgb_to_oklab(float4 color) {
  // Convert non-linear sRGB to linear sRGB
  color = float4(srgb_to_linear(color.rgb), color.a);

  float l = 0.4122214708 * color.r + 0.5363325363 * color.g + 0.0514459929 * color.b;
  float m = 0.2119034982 * color.r + 0.6806995451 * color.g + 0.1073969566 * color.b;
  float s = 0.0883024619 * color.r + 0.2817188376 * color.g + 0.6299787005 * color.b;

  float l_ = pow(l, 1.0/3.0);
  float m_ = pow(m, 1.0/3.0);
  float s_ = pow(s, 1.0/3.0);

  return float4(
   	0.2104542553 * l_ + 0.7936177850 * m_ - 0.0040720468 * s_,
   	1.9779984951 * l_ - 2.4285922050 * m_ + 0.4505937099 * s_,
   	0.0259040371 * l_ + 0.7827717662 * m_ - 0.8086757660 * s_,
   	color.a
  );
}

// Converts an Oklab color to the sRGB color space.
float4 oklab_to_srgb(float4 color) {
  float l_ = color.r + 0.3963377774 * color.g + 0.2158037573 * color.b;
  float m_ = color.r - 0.1055613458 * color.g - 0.0638541728 * color.b;
  float s_ = color.r - 0.0894841775 * color.g - 1.2914855480 * color.b;

  float l = l_ * l_ * l_;
  float m = m_ * m_ * m_;
  float s = s_ * s_ * s_;

  float3 linear_rgb = float3(
   	4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
   	-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
   	-0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s
  );

  // Convert linear sRGB to non-linear sRGB
  return float4(linear_to_srgb(linear_rgb), color.a);
}

float4 to_device_position_impl(float2 position,
                               constant Size_DevicePixels *input_viewport_size) {
  float2 viewport_size = float2((float)input_viewport_size->width,
                                (float)input_viewport_size->height);
  float2 device_position =
      position / viewport_size * float2(2., -2.) + float2(-1., 1.);
  return float4(device_position, 0., 1.);
}

float4 to_device_position(float2 unit_vertex, Bounds_ScaledPixels bounds,
                          constant Size_DevicePixels *input_viewport_size) {
  float2 position =
      unit_vertex * float2(bounds.size.width, bounds.size.height) +
      float2(bounds.origin.x, bounds.origin.y);
  return to_device_position_impl(position, input_viewport_size);
}

float4 to_device_position_transformed(float2 unit_vertex, Bounds_ScaledPixels bounds,
                          TransformationMatrix transformation,
                          constant Size_DevicePixels *input_viewport_size) {
  float2 position =
      unit_vertex * float2(bounds.size.width, bounds.size.height) +
      float2(bounds.origin.x, bounds.origin.y);

  // Apply the transformation matrix to the position via matrix multiplication.
  float2 transformed_position = float2(0, 0);
  transformed_position[0] = position[0] * transformation.rotation_scale[0][0] + position[1] * transformation.rotation_scale[0][1];
  transformed_position[1] = position[0] * transformation.rotation_scale[1][0] + position[1] * transformation.rotation_scale[1][1];

  // Add in the translation component of the transformation matrix.
  transformed_position[0] += transformation.translation[0];
  transformed_position[1] += transformation.translation[1];

  float2 viewport_size = float2((float)input_viewport_size->width,
                                (float)input_viewport_size->height);
  float2 device_position =
      transformed_position / viewport_size * float2(2., -2.) + float2(-1., 1.);
  return float4(device_position, 0., 1.);
}


float2 to_tile_position(float2 unit_vertex, AtlasTile tile,
                        constant Size_DevicePixels *atlas_size) {
  float2 tile_origin = float2(tile.bounds.origin.x, tile.bounds.origin.y);
  float2 tile_size = float2(tile.bounds.size.width, tile.bounds.size.height);
  return (tile_origin + unit_vertex * tile_size) /
         float2((float)atlas_size->width, (float)atlas_size->height);
}

// Selects corner radius based on quadrant.
float pick_corner_radius(float2 center_to_point, Corners_ScaledPixels corner_radii) {
  if (center_to_point.x < 0.) {
    if (center_to_point.y < 0.) {
      return corner_radii.top_left;
    } else {
      return corner_radii.bottom_left;
    }
  } else {
    if (center_to_point.y < 0.) {
      return corner_radii.top_right;
    } else {
      return corner_radii.bottom_right;
    }
  }
}

// Signed distance of the point to the quad's border - positive outside the
// border, and negative inside.
float quad_sdf(float2 point, Bounds_ScaledPixels bounds,
               Corners_ScaledPixels corner_radii) {
    float2 half_size = float2(bounds.size.width, bounds.size.height) / 2.0;
    float2 center = float2(bounds.origin.x, bounds.origin.y) + half_size;
    float2 center_to_point = point - center;
    float corner_radius = pick_corner_radius(center_to_point, corner_radii);
    float exponent = corner_exponent(float2(corner_radius, corner_radius), half_size);
    float2 corner_to_point = fabs(center_to_point) - half_size;
    float2 corner_center_to_point = corner_to_point + corner_radius;
    return quad_sdf_impl(corner_center_to_point, corner_radius, exponent);
}

// BEGIN GENERATED glass.slang corners
// Cortland uses continuous corners across quads, sprites, clips, and glass.
// Ease to circular arcs as opposing corners meet at a center axis.
float corner_exponent(float2 radius, float2 half_size) {
    float2 ratio = radius / max(half_size, float2(1e-6));
    return all(radius == 0.0) ? 2.0 : mix(4.6, 2.0, smoothstep(0.85, 1.0, max(ratio.x, ratio.y)));
}

// Distance and outward normal of a superellipse in the positive quadrant.
// Gradient normalization gives a pixel-space distance at the antialiased edge.
float3 superellipse_corner(float2 point, float2 radius, float exponent) {
    float2 unit = point / radius;
    float2 powers = pow(unit, float2(exponent, exponent));
    float norm = pow(powers.x + powers.y, 1.0 / exponent);
    float2 gradient = pow(unit / max(norm, 1e-6), float2(exponent - 1.0, exponent - 1.0)) / radius;
    float magnitude = max(length(gradient), 1e-6);
    return float3((norm - 1.0) / magnitude, gradient / magnitude);
}

float quad_sdf_impl(float2 point, float radius, float exponent) {
    if (radius > 0.0 && point.x > 0.0 && point.y > 0.0) {
        return superellipse_corner(point, float2(radius, radius), exponent).x;
    }
    return max(point.x, point.y) - radius;
}
// END GENERATED glass.slang corners

ClippedVertex clip_to_mask(float2 unit_vertex, Bounds_ScaledPixels bounds,
                           Bounds_ScaledPixels mask) {
  float2 bounds_origin = float2(bounds.origin.x, bounds.origin.y);
  float2 bounds_size = float2(bounds.size.width, bounds.size.height);
  float2 mask_origin = float2(mask.origin.x, mask.origin.y);
  float2 mask_size = float2(mask.size.width, mask.size.height);
  float2 origin = max(bounds_origin, mask_origin);
  float2 corner = min(bounds_origin + bounds_size, mask_origin + mask_size);
  float2 size = max(corner - origin, float2(0.));

  ClippedVertex result;
  result.position = origin + unit_vertex * size;
  result.unit_vertex = (result.position - bounds_origin) / bounds_size;
  return result;
}

float4 distance_from_clip_rect_transformed(float2 unit_vertex, Bounds_ScaledPixels bounds,
                               Bounds_ScaledPixels clip_bounds, TransformationMatrix transformation) {
  float2 position =
      unit_vertex * float2(bounds.size.width, bounds.size.height) +
      float2(bounds.origin.x, bounds.origin.y);
  float2 transformed_position = float2(0, 0);
  transformed_position[0] = position[0] * transformation.rotation_scale[0][0] + position[1] * transformation.rotation_scale[0][1];
  transformed_position[1] = position[0] * transformation.rotation_scale[1][0] + position[1] * transformation.rotation_scale[1][1];
  transformed_position[0] += transformation.translation[0];
  transformed_position[1] += transformation.translation[1];

  return float4(transformed_position.x - clip_bounds.origin.x,
                clip_bounds.origin.x + clip_bounds.size.width - transformed_position.x,
                transformed_position.y - clip_bounds.origin.y,
                clip_bounds.origin.y + clip_bounds.size.height - transformed_position.y);
}

float4 over(float4 below, float4 above) {
  float alpha = above.a + below.a * (1.0 - above.a);
  float3 premultiplied =
      above.rgb * above.a + below.rgb * below.a * (1.0 - above.a);
  return float4(premultiplied / (alpha == 0.0 ? 1.0 : alpha), alpha);
}

PreparedBackground prepare_background(Background background) {
  PreparedBackground prepared;
  prepared.tag = background.tag;
  prepared.color1 = float4(0.0);
  prepared.direction = float2(0.0);

  if (background.tag == 1u) {
    // -90 degrees to match the CSS gradient angle.
    float radians = (fmod(background.gradient_angle_or_pattern_height, 360.0) - 90.0) *
                    (M_PI_F / 180.0);
    prepared.direction = float2(cos(radians), sin(radians));
    prepared.color0 = hsla_to_rgba(background.colors[0].color);
    prepared.color1 = hsla_to_rgba(background.colors[1].color);
    // Interpolating in Oklab means converting the endpoints once rather
    // than at every stop evaluation.
    if (background.color_space == 1u) {
      prepared.color0 = srgb_to_oklab(prepared.color0);
      prepared.color1 = srgb_to_oklab(prepared.color1);
    }
  } else {
    prepared.color0 = hsla_to_rgba(background.solid);
  }

  return prepared;
}

// Ordered (Bayer 4x4) dither threshold, remapped to [-1, +1].
float dither_offset(float2 position) {
  uint2 cell = uint2(position) & uint2(3u);
  uint z = cell.x ^ cell.y;
  uint threshold = ((z & 1u) << 3) | ((cell.y & 1u) << 2) | (z & 2u) |
                   ((cell.y & 2u) >> 1);
  return (float(threshold) + 0.5) * (1.0 / 8.0) - 1.0;
}

float4 background_color(PreparedBackground prepared, Background background,
                        Bounds_ScaledPixels bounds, float2 position) {
  float4 color = prepared.color0;
  if (prepared.tag == 0u) {
    return color;
  }

  float2 origin = float2(bounds.origin.x, bounds.origin.y);
  float2 size = float2(bounds.size.width, bounds.size.height);

  switch (prepared.tag) {
    case 1: {
      float2 direction = prepared.direction;

      // Expand the short side to be the same as the long side
      if (size.x > size.y) {
        direction.y *= size.y / size.x;
      } else {
        direction.x *= size.x / size.y;
      }

      float extent = abs(direction.x) > abs(direction.y) ? size.x : size.y;
      float direction_length = length(direction);
      float span = background.colors[1].percentage - background.colors[0].percentage;
      // The half-extent term is exactly half of `extent`, so the
      // position-independent part reduces to this.
      float offset = 0.5 - background.colors[0].percentage;

      // t = dot(position - center, gradient.xy) + gradient.z
      float3 gradient = float3(0.0);
      if (direction_length != 0.0 && extent != 0.0) {
        if (span == 0.0) {
          const float STEP = 1e30;
          gradient = float3(direction / (direction_length * extent) * STEP, offset * STEP);
        } else {
          gradient = float3(direction / (direction_length * extent * span), offset / span);
        }
      }
      float2 center = origin + size * 0.5;
      float t = saturate(dot(position - center, gradient.xy) + gradient.z);
      color = mix(prepared.color0, prepared.color1, t);
      if (background.color_space == 1u) {
        color = oklab_to_srgb(color);
      }

      // Dither to reduce banding in gradients (especially dark/alpha).
      float dither = dither_offset(position);
      color.rgb += dither * 1.0 / 255.0;
      color.a += dither * 1.5 / 255.0;
      break;
    }
    case 2: {
      float pattern_height_encoded = background.gradient_angle_or_pattern_height;
      float pattern_width = (pattern_height_encoded / 65535.0) / 255.0;
      float pattern_interval = fmod(pattern_height_encoded, 65535.0) / 255.0;
      float pattern_height = pattern_width + pattern_interval;
      // Only the rotated x coordinate is used, and multiplying by the
      // rotation reduces it to dot(v, float2(cos a, sin a)).
      float stripe_angle = M_PI_F / 4.0;
      float2 stripe_direction = float2(cos(stripe_angle), sin(stripe_angle));
      float pattern_period = pattern_height * sin(stripe_angle);
      float threshold = pattern_period * (pattern_width / pattern_height) / 2.0;
      float pattern = fmod(dot(position - origin, stripe_direction), pattern_period);
      float distance = min(pattern, pattern_period - pattern) - threshold;
      color.a *= saturate(0.5 - distance);
      break;
    }
    case 3: {
      // checkerboard
      float cell_size = background.gradient_angle_or_pattern_height;
      float2 relative_position = position - origin;
      float x_index = floor(relative_position.x / cell_size);
      float y_index = floor(relative_position.y / cell_size);
      color.a *= saturate(fmod(x_index + y_index, 2.0));
      break;
    }
  }

  return color;
}

bool has_rounded_corners(Corners_ScaledPixels corner_radii) {
  return corner_radii.top_left != 0.0 || corner_radii.top_right != 0.0 ||
         corner_radii.bottom_right != 0.0 || corner_radii.bottom_left != 0.0;
}

bool has_border(Edges_ScaledPixels border_widths) {
  return border_widths.top != 0.0 || border_widths.right != 0.0 ||
         border_widths.bottom != 0.0 || border_widths.left != 0.0;
}

bool is_shaped(Quad quad) {
  return has_rounded_corners(quad.corner_radii) || has_border(quad.border_widths);
}

// ============================================================================
// Cortland Real-Time GPU Liquid Glass Backdrop Blur & Snell Refraction Pass
// ============================================================================

struct LgFullscreenOut {
  float4 position [[position]];
  float2 uv;
};

vertex LgFullscreenOut lg_fullscreen_vertex(uint vid [[vertex_id]]) {
  float2 pos;
  float2 uv;
  if (vid == 0u) {
    pos = float2(-1.0, -1.0);
    uv = float2(0.0, 1.0);
  } else if (vid == 1u) {
    pos = float2(3.0, -1.0);
    uv = float2(2.0, 1.0);
  } else {
    pos = float2(-1.0, 3.0);
    uv = float2(0.0, -1.0);
  }
  return LgFullscreenOut{float4(pos, 0.0, 1.0), uv};
}

// The retained base: copied under each frame, and cleared where it is repainted.
fragment float4 base_copy_fragment(LgFullscreenOut in [[stage_in]],
                                   texture2d<float> base [[texture(0)]]) {
  return base.read(uint2(in.position.xy));
}

fragment float4 base_clear_fragment(LgFullscreenOut in [[stage_in]],
                                    constant float4 &color [[buffer(0)]]) {
  return color;
}

// Light ~2.5pt separable Gaussian frost (preserves recognizable shapes behind glass
// like Apple's real Liquid Glass instead of turning background text into flat mush).
constant float LG_BLUR_WEIGHTS[5] = {
  0.22702703, 0.19459459, 0.12162162, 0.05405405, 0.01621622
};
constant float LG_BLUR_OFFSETS[5] = {
  0.0, 1.3846154, 2.7692308, 4.1538462, 5.5384615
};

fragment float4 lg_blur_h_fragment(
    LgFullscreenOut in [[stage_in]],
    texture2d<float> src_tex [[texture(0)]],
    constant float &sample_step [[buffer(0)]]) {
  constexpr sampler linear_clamp(coord::normalized, address::clamp_to_edge, filter::linear);
  float inv_w = sample_step / max(float(src_tex.get_width()), 1.0);
  float4 acc = src_tex.sample(linear_clamp, in.uv) * LG_BLUR_WEIGHTS[0];
  for (int i = 1; i < 5; ++i) {
    float dx = LG_BLUR_OFFSETS[i] * inv_w;
    acc += src_tex.sample(linear_clamp, in.uv + float2(dx, 0.0)) * LG_BLUR_WEIGHTS[i];
    acc += src_tex.sample(linear_clamp, in.uv - float2(dx, 0.0)) * LG_BLUR_WEIGHTS[i];
  }
  return acc;
}

fragment float4 lg_blur_v_fragment(
    LgFullscreenOut in [[stage_in]],
    texture2d<float> src_tex [[texture(0)]],
    constant float &sample_step [[buffer(0)]]) {
  constexpr sampler linear_clamp(coord::normalized, address::clamp_to_edge, filter::linear);
  float inv_h = sample_step / max(float(src_tex.get_height()), 1.0);
  float4 acc = src_tex.sample(linear_clamp, in.uv) * LG_BLUR_WEIGHTS[0];
  for (int i = 1; i < 5; ++i) {
    float dy = LG_BLUR_OFFSETS[i] * inv_h;
    acc += src_tex.sample(linear_clamp, in.uv + float2(0.0, dy)) * LG_BLUR_WEIGHTS[i];
    acc += src_tex.sample(linear_clamp, in.uv - float2(0.0, dy)) * LG_BLUR_WEIGHTS[i];
  }
  return acc;
}

float3 lg_squircle_distance_and_normal(float2 p, float2 half_size, float r) {
  float2 b = max(half_size - float2(r), float2(0.0));
  float2 q = abs(p) - b;
  float2 s = float2(p.x >= 0.0 ? 1.0 : -1.0, p.y >= 0.0 ? 1.0 : -1.0);
  if (r > 0.0 && q.x > 0.0 && q.y > 0.0) {
    float3 corner = superellipse_corner(q, float2(r), corner_exponent(float2(r), half_size));
    return float3(corner.x, s * corner.yz);
  }
  if (q.x > q.y) {
    return float3(q.x - r, s.x, 0.0);
  } else {
    return float3(q.y - r, 0.0, s.y);
  }
}

// Exact 1D convex-squircle Snell displacement (kube.io / Apple Liquid Glass physics):
// Profile h(t) = (1 - (1 - t)^4)^(1/4) rises steeply from the rim (t=0) and flattens
// at the interior (t=1). A straight-down view ray refracts INWARD toward the pill
// center by angle (theta_i - theta_t) across the slab height (h * bezel_h + thickness).
float lg_snell_displacement(float sin_i, float cos_i, float ior, float remaining_h) {
  float sin_t = min(sin_i / ior, 0.999);
  float cos_t = sqrt(max(1.0 - sin_t * sin_t, 1e-6));
  float num = max(sin_i * cos_t - cos_i * sin_t, 0.0);
  float den = max(cos_i * cos_t + sin_i * sin_t, 1e-5);
  return remaining_h * (num / den);
}

fragment float4 lg_glass_fragment(
    QuadFragmentInput input [[stage_in]],
    constant Quad *quads [[buffer(QuadInputIndex_Quads)]],
    constant Size_DevicePixels *viewport_size [[buffer(1)]],
    texture2d<float> backdrop_sharp [[texture(0)]],
    texture2d<float> backdrop_blur [[texture(1)]],
    texture2d<float> backdrop_diffuse [[texture(2)]]) {
  constexpr sampler linear_clamp(coord::normalized, address::clamp_to_edge, filter::linear);

  Quad quad = quads[input.quad_id & ~PLAIN_GRADIENT_FLAG];
  float2 q_origin = float2(quad.bounds.origin.x, quad.bounds.origin.y);
  float2 q_size = float2(quad.bounds.size.width, quad.bounds.size.height);
  float2 half_size = q_size * 0.5;
  float2 local_p = (input.position.xy - q_origin) - half_size;
  float min_dim = min(q_size.x, q_size.y);

  // Decode sentinel mode:
  // -7331.0/-7332.0 = clear dark/light glass, -7333.0/-7334.0 = frosted dark/light glass,
  // -7335.0/-7336.0 = top/bottom scroll-edge blur,
  // -7337.0/-7338.0 = left/right scroll-edge blur, -7339.0/-7340.0 = tinted dark/light glass
  float sentinel = quad.background.gradient_angle_or_pattern_height;
  float2 inv_vp = 1.0 / max(float2(float(viewport_size->width), float(viewport_size->height)), float2(1.0));
  float2 base_uv = input.position.xy * inv_vp;

  if (sentinel < -7334.5 && sentinel > -7338.5) {
    bool horizontal = sentinel < -7336.5;
    bool leading = horizontal ? sentinel > -7337.5 : sentinel > -7335.5;
    float2 local = saturate((input.position.xy - q_origin) / max(q_size, float2(1.0)));
    float progress = horizontal ? local.x : local.y;
    float edge_t = leading ? 1.0 - progress : progress;
    // Resolve fine detail before fading broad color into the surface.
    // BEGIN GENERATED glass.slang edge
    float softening = smoothstep(0.04, 0.82, edge_t);
    float falloff = smoothstep(0.14, 1.0, edge_t);
    float coverage = mix(softening, 1.0, falloff);
    // END GENERATED glass.slang edge

    // Opaque surfaces supply their actual gradient. Glass popovers reserve a
    // clear gutter inside the glass so the effect never samples neighboring chrome.
    Background surface = quad.background;
    float placement = surface.colors[1].percentage;
    bool fullscreen = surface.colors[0].percentage < 0.0;
    bool ambient = !fullscreen && placement > 0.75;
    surface.gradient_angle_or_pattern_height = fullscreen ? 90.0
        : ambient ? surface.colors[0].percentage * 360.0 : 180.0;
    surface.colors[0].percentage = 0.0;
    surface.colors[1].percentage = 1.0;
    Bounds_ScaledPixels surface_bounds = quad.bounds;
    if (ambient) {
      surface_bounds = {{0.0, 0.0}, {float(viewport_size->width), float(viewport_size->height)}};
    }
    float3 clean;
    if (!fullscreen && placement < 0.25) {
      float2 direction = horizontal ? float2(1.0, 0.0) : float2(0.0, 1.0);
      float distance = leading ? -progress * dot(q_size, direction) - 2.0
                               : (1.0 - progress) * dot(q_size, direction) + 2.0;
      clean = backdrop_sharp.sample(linear_clamp, base_uv + direction * distance * inv_vp).rgb;
    } else {
      clean = background_color(prepare_background(surface), surface, surface_bounds, input.position.xy).rgb;
    }
    // A binomial kernel widens the existing Gaussian without another render pass.
    // Keep the widening taps within the padding in glass_sample_bounds.
    float span = horizontal ? q_size.x : q_size.y;
    // BEGIN GENERATED glass.slang blur
    float radius = min(span * 0.065, 5.0) * smoothstep(0.12, 0.82, edge_t);
    float2 dx = float2(radius * inv_vp.x, 0.0);
    float2 dy = float2(0.0, radius * inv_vp.y);
    float3 blurred = backdrop_blur.sample(linear_clamp, base_uv).rgb * 0.25;
    blurred += 0.125 * (
        backdrop_blur.sample(linear_clamp, base_uv + dx).rgb +
        backdrop_blur.sample(linear_clamp, base_uv - dx).rgb +
        backdrop_blur.sample(linear_clamp, base_uv + dy).rgb +
        backdrop_blur.sample(linear_clamp, base_uv - dy).rgb);
    blurred += 0.0625 * (
        backdrop_blur.sample(linear_clamp, base_uv + dx + dy).rgb +
        backdrop_blur.sample(linear_clamp, base_uv - dx - dy).rgb +
        backdrop_blur.sample(linear_clamp, base_uv + dx - dy).rgb +
        backdrop_blur.sample(linear_clamp, base_uv - dx + dy).rgb);
    // END GENERATED glass.slang blur

    // Alpha blending supplies the remaining sharp content from the framebuffer.
    float3 blended = mix(blurred, clean, falloff / max(coverage, 0.0001));
    return float4(blended, coverage * quad.background.colors[0].color.a);
  }

  bool tinted = sentinel < -7338.5;
  float radius = quad.background.colors[1].color.l * min_dim;
  float3 sdf = lg_squircle_distance_and_normal(local_p, half_size, radius);
  float d = sdf.x;
  float2 n = sdf.yz; // outward unit normal
  if (d > 0.75) {
    discard_fragment();
  }
  float aa_alpha = smoothstep(0.75, -0.75, d);
  float depth = max(-d, 0.0);

  bool frosted = !tinted && sentinel < -7332.5;
  bool dark = tinted ? sentinel > -7339.5
                     : sentinel > -7331.5 || (frosted && sentinel > -7333.5);
  float tint_strength = clamp(quad.background.colors[0].percentage, 0.0, 0.96);
  float material_parameter = quad.background.colors[1].percentage;
  bool active = !frosted && !tinted && material_parameter > 0.5;
  bool readable_body = !frosted && !tinted && fract(material_parameter) > 0.1;
  float4 tint_rgba = hsla_to_rgba(quad.background.colors[0].color);

  // Convex squircle lens geometry in device pixels (calibrated for Apple Liquid Glass's
  // deeper curved bevel stretch and lush endcap wrapping).
  // BEGIN GENERATED glass.slang bezel
  float bezel_w = clamp(min_dim * 0.38, 18.0, 50.0);
  if (frosted) {
    // Finish the optical bevel before the flat, unshifted body of the panel.
    bezel_w = min(bezel_w, material_parameter);
  }
  float bezel_h = bezel_w * 0.72;
  float glass_thickness = bezel_w * 0.92;
  float max_interior = min(half_size.x, half_size.y);
  float t = clamp(depth / bezel_w, 0.0, 1.0);
  float axis_fade = smoothstep(max_interior, max_interior * 0.40, depth);

  // Convex squircle height h(t) = (1 - (1 - t)^4)^(1/4) and analytical slope dh/dt
  float x = clamp(1.0 - t, 0.0, 0.9995);
  float x4 = x * x * x * x;
  float h = pow(max(1.0 - x4, 1e-5), 0.25);
  float dh_dt = (x * x * x) / max(h * h * h, 1e-4);
  float abs_slope = dh_dt * (bezel_h / bezel_w);
  float cos_theta = 1.0 / sqrt(1.0 + abs_slope * abs_slope);
  // END GENERATED glass.slang bezel
  float sin_theta = abs_slope * cos_theta;
  float sin_theta_t = min(sin_theta / 1.50, 0.999);
  float cos_theta_t = sqrt(max(1.0 - sin_theta_t * sin_theta_t, 0.16));
  float remaining_h = (h * bezel_h + glass_thickness) * axis_fade;

  float disp_g = lg_snell_displacement(sin_theta, cos_theta, 1.50, remaining_h);
  if (tinted) {
    // BEGIN GENERATED glass.slang tinted
    // The diffuse texture removes fine detail before refraction or tint.
    float device_scale = max(material_parameter, 1e-4);
    float warp = disp_g * 0.35;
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
    if (tint_strength >= 0.94) {
      color = mix(base, tint_rgba.rgb, tint_strength);
    } else {
      float base_luma = dot(base, float3(0.2126, 0.7152, 0.0722));
      if (!dark && base_luma < 0.62) {
        float deficit = 0.62 - base_luma;
        float target = 0.62 - (deficit / (1.0 + deficit * 3.5)) * 0.55;
        base = clamp(base + float3(target - base_luma), 0.0, 1.0);
        base_luma = target;
      }
      float chroma = max(base.r, max(base.g, base.b)) - min(base.r, min(base.g, base.b));
      // Preserve color even in dark artwork and roll off highlights under white labels.
      float toe = 0.012 * smoothstep(0.02, 0.10, base_luma) * (1.0 - smoothstep(0.08, 0.27, base_luma));
      float body_luma = dark ? 0.127 + 0.448 * base_luma + toe - 0.030 * smoothstep(0.76, 1.0, base_luma)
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
    // END GENERATED glass.slang tinted

    float top = pow(max(-n.y, 0.0), 2.2);
    float quiet_bottom = 1.0 - 0.35 * max(n.y, 0.0);
    if (dark) {
      float rim_depth = 1.5 * point_depth;
      float horizontal = local_p.x / max(half_size.x, 1.0);
      // A finite overhead reflection tapers before it reaches the sidewalls.
      float reflected = smoothstep(-0.90, -0.52, horizontal) * (1.0 - smoothstep(0.31, 0.94, horizontal));
      float key = mix(0.27, 1.0, reflected) + 0.28 * (1.0 - smoothstep(0.0, 0.36, abs(horizontal + 0.26)));
      float lip = 1.0 - smoothstep(0.40, 1.35, rim_depth);
      float shoulder = (1.0 - smoothstep(0.0, 11.0, rim_depth)) * (0.008 * quiet_bottom + 0.049 * top * key);
      float specular = top * key * 0.382 * exp(-1.05 * rim_depth) *
                       (1.0 - smoothstep(1.18, 2.16, rim_depth));
      float counterlight = 0.27 * bottom * bottom * (1.0 - smoothstep(0.05, 1.68, point_depth));
      float rim = lip * (0.055 + 0.016 * max(-n.x, 0.0)) * quiet_bottom + shoulder + specular + counterlight;
      color = color + (1.0 - color) * rim;
    } else {
      float outer_hair = (1.0 - smoothstep(0.0, 1.9, depth)) * (0.10 - 0.04 * top);
      color *= (1.0 - outer_hair);
      float inner_top = smoothstep(0.8, 1.8, depth) * (1.0 - smoothstep(2.0, 4.0, depth)) * top * 0.48;
      float shoulder = (1.0 - smoothstep(0.0, 10.0, depth)) * top * 0.04;
      color = color + (1.0 - color) * (inner_top + shoulder);
    }
    return float4(clamp(color, 0.0, 1.0), aa_alpha * tint_rgba.a);
  }

  // 1. Physical 3-channel Cauchy dispersion (R bends less, B bends more) sampled
  //    INWARD (-n) so the convex glass rim stretches & magnifies background text/art.
  //    Flat interior pixels (t >= 0.999) have zero refraction and zero rim crispness,
  //    so a single blurred tap is exact.
  float3 color;
  if (t >= 0.999) {
    float2 uv = clamp(base_uv, float2(0.001), float2(0.999));
    color = backdrop_blur.sample(linear_clamp, uv).rgb;
  } else {
    float disp_r = lg_snell_displacement(sin_theta, cos_theta, 1.43, remaining_h);
    float disp_b = lg_snell_displacement(sin_theta, cos_theta, 1.59, remaining_h);

    float2 uv_r = clamp(base_uv - n * disp_r * inv_vp, float2(0.001), float2(0.999));
    float2 uv_g = clamp(base_uv - n * disp_g * inv_vp, float2(0.001), float2(0.999));
    float2 uv_b = clamp(base_uv - n * disp_b * inv_vp, float2(0.001), float2(0.999));

    // Sample BOTH sharp live framebuffer (crisp stretched bevel) and light ~2.5pt frost
    // (softly frosted interior where underlying text remains subtly recognizable).
    float3 sharp_col = float3(
      backdrop_sharp.sample(linear_clamp, uv_r).r,
      backdrop_sharp.sample(linear_clamp, uv_g).g,
      backdrop_sharp.sample(linear_clamp, uv_b).b
    );
    float3 blur_col = float3(
      backdrop_blur.sample(linear_clamp, uv_r).r,
      backdrop_blur.sample(linear_clamp, uv_g).g,
      backdrop_blur.sample(linear_clamp, uv_b).b
    );

    float rim_crispness = pow(1.0 - t, 1.45) * (frosted ? 0.18 : 0.82);
    color = mix(blur_col, sharp_col, rim_crispness);
  }

  // 2. Optical glass vibrancy: refracted colors retain richness instead of washing out
  // BEGIN GENERATED glass.slang reflection
  float base_luma = dot(color, float3(0.2126, 0.7152, 0.0722));
  color = clamp(mix(float3(base_luma), color, 1.14), 0.0, 1.0);

  // 3. Grazing-angle Fresnel environment reflection (picks up glowing rim color from
  //    adjacent artwork/background along the curved walls, 1 cached L1 tap)
  float fresnel_raw = 0.04 + 0.96 * pow(1.0 - cos_theta, 5.0);
  float rim_env_mask = fresnel_raw * (1.0 - t) * axis_fade;
  if (rim_env_mask > 0.004) {
    float2 env_uv = clamp(base_uv + n * (bezel_w * 0.65) * inv_vp, float2(0.001), float2(0.999));
    float3 env_col = backdrop_blur.sample(linear_clamp, env_uv).rgb;
    color = mix(color, env_col, clamp(rim_env_mask * 0.34, 0.0, 0.32));
  }

  // 4. Beer-Lambert optical path depth: rays traversing the steeper bevel travel a
  //    longer path through glass, naturally deepening edge volume while keeping center clear
  float optical_path = clamp(1.0 / cos_theta_t, 1.0, 2.2);
  float beer_tint = clamp(tint_strength * (0.85 + 0.18 * (optical_path - 1.0)), 0.0, 0.96);

  float luma = dot(color, float3(0.2126, 0.7152, 0.0722));
  float3 adaptive_tint;
  if (frosted) {
    color = float3(luma);
  }
  if (frosted) {
    adaptive_tint = tint_rgba.rgb;
  } else if (active) {
    float lift = dark ? 0.10 : 0.0;
    adaptive_tint = clamp(tint_rgba.rgb * (0.86 + 0.24 * luma) + lift, 0.0, 1.0);
  } else if (dark) {
    // Clear, untinted crystal glass over dark regions: a whisper of luminous sheen
    // that fades out over bright regions so highlights never wash out white text.
    float bright_fade = 1.0 - smoothstep(0.35, 0.85, luma);
    float clear_sheen = 0.82 * bright_fade + 0.42 * (1.0 - bright_fade);
    adaptive_tint = float3(clear_sheen);
  } else {
    float bright = 0.95 + luma * 0.04;
    adaptive_tint = float3(bright);
  }
  color = mix(color, adaptive_tint, frosted ? tint_strength : beer_tint);
  // END GENERATED glass.slang reflection

  // 4b. Luminance-adaptive readability shoulder (matching native Apple Liquid Glass):
  //     Leaves dark backdrops crystal clear (zero dark smoked tint!) while smoothly
  //     compressing bright highlights underneath (e.g. white album art or studio walls)
  //     into a translucent mid-tone ceiling (~0.51 luma) so white foreground text and
  //     icons remain effortlessly readable everywhere with zero extra texture taps.
  // BEGIN GENERATED glass.slang contrast
  float cur_luma = dot(color, float3(0.2126, 0.7152, 0.0722));
  if (dark && !active && cur_luma > 0.34) {
    float excess = cur_luma - 0.34;
    float target_luma = 0.34 + (excess / (1.0 + excess * 3.6)) * 0.88;
    float scale = target_luma / max(cur_luma, 1e-4);
    float3 compressed = color * scale;
    float desat = smoothstep(0.45, 0.95, cur_luma) * 0.20;
    color = mix(compressed, float3(target_luma), desat);
    luma = target_luma;
  } else if (!dark && !active && cur_luma < 0.62) {
    float deficit = 0.62 - cur_luma;
    float target_luma = 0.62 - (deficit / (1.0 + deficit * 3.2)) * 0.78;
    color = clamp(color + float3(target_luma - cur_luma), 0.0, 1.0);
    luma = target_luma;
  }
  // END GENERATED glass.slang contrast

  // 5. Caustic light concentration: convex rim subtly focuses bright backdrop energy
  //    along the inner shoulder of the bevel (zero extra texture taps)
  // BEGIN GENERATED glass.slang lighting
  float caustic_band = smoothstep(0.02, 0.28, t) * smoothstep(0.88, 0.22, t) * axis_fade;
  float caustic_gain = caustic_band * (dark ? 0.065 : 0.09) * (0.45 + 0.85 * luma);
  color = clamp(color + color * caustic_gain + float3(caustic_gain * 0.35), 0.0, 1.0);

  // 6. Crisp two-sided Apple Liquid Glass specular rim + Schlick Fresnel
  //    (with subtle outer micro-contrast hair over bright backdrops so pill edges stay defined)
  float2 light_dir = float2(-0.34896, -0.93714);
  float ndotl = dot(n, light_dir);
  float bevel = clamp(min_dim * 0.08, 3.5, 7.5);
  float bevel_band = 1.0 - smoothstep(0.0, 1.0, clamp(depth / bevel, 0.0, 1.0));
  float key_lobe = pow(max(ndotl, 0.0), 5.0);
  float counter_lobe = pow(max(-ndotl, 0.0), 7.0) * 0.42;
  float edge_px = 1.0 - smoothstep(0.0, 2.2, depth);
  // END GENERATED glass.slang lighting
  if (!frosted && dark && cur_luma > 0.48) {
    float outer_hair = (1.0 - smoothstep(0.0, 1.3, depth)) * smoothstep(0.48, 0.85, cur_luma) * 0.22;
    color *= (1.0 - outer_hair);
  }
  float dir_edge = frosted ? 0.0 : edge_px * (0.18 + 0.64 * max(ndotl, 0.0) + 0.34 * max(-ndotl, 0.0));
  float fresnel = fresnel_raw * bevel_band;

  float spec_gain = dark ? 0.60 : 0.78;
  float specular = ((key_lobe + counter_lobe) * bevel_band * 0.36 + dir_edge * 0.78 + fresnel * 0.30) * spec_gain;
  color = clamp(1.0 - (1.0 - color) * (1.0 - clamp(specular, 0.0, 0.90)), 0.0, 1.0);

  if (readable_body) {
    // Match the baked lens shoulder and keep the outer specular rim.
    float3 toward_foreground = dark ? color : 1.0 - color;
    // BEGIN GENERATED glass.slang body
    float brightness = sqrt(dot(toward_foreground * toward_foreground, float3(0.2126, 0.7152, 0.0722)));
    float excess = max(brightness - 0.18, 0.0);
    float rolloff = 1.0 - 1.0 / (1.0 + excess / 0.08);
    float gain = 1.0 - smoothstep(0.0, 3.0, depth) * excess / max(brightness, 1e-4) * rolloff;
    // END GENERATED glass.slang body
    color = dark ? toward_foreground * gain : 1.0 - toward_foreground * gain;
  }

  return float4(color, aa_alpha * tint_rgba.a);
}
