//! A selected-source association, not a certificate about the generated trim.

use solidcore_record::brep::{Brep, Face, Surface};

use super::{Carrier, I, carrier_over, quadratic_domain, rim, source_rim_bounds, span_bounds, trim::seamed_loop};

pub(in crate::splitface) struct AtlasPair {
    pub(in crate::splitface) source: Chart,
    pub(in crate::splitface) generated: Chart,
    pub(in crate::splitface) world_axis: usize,
    /// Upper bound in mm at a common normalized angle and nominal world height (where both
    /// affine height maps have that height). Not a bound on either trim's clearance.
    pub(in crate::splitface) pair_error: f64,
    pub(in crate::splitface) source_seam_error: f64,
    pub(in crate::splitface) source_rim_errors: [f64; 2],
}

pub(in crate::splitface) struct Chart {
    pub(in crate::splitface) angular_axis: usize,
    /// Raw knots corresponding, in order, to canonical angles 0, 1, 2, 3, 4.
    /// Here angle is a continuous chart coordinate in span units, not measured radians.
    pub(in crate::splitface) angular_knots: [f64; 5],
    pub(in crate::splitface) axial_knots: [f64; 2],
    /// Enclosures of the nominal world heights at each axial knot. Interpolate these
    /// exact reference heights affinely; `height_error` covers the actual carrier height.
    pub(in crate::splitface) reference_heights: [[f64; 2]; 2],
    pub(in crate::splitface) height_error: f64,
    /// Radial sense of the raw UV normal; not the shell's material side.
    pub(in crate::splitface) natural_outward: bool,
    pub(in crate::splitface) carrier_error: f64,
}

/// Requires trusted outward native shell orientation (structural validation is not
/// orientation validation). The source must be the actual selected, fully proved band.
/// The generated trim has not been proved simple or assigned a branch by this function.
pub(in crate::splitface) fn pair(source: &Brep, source_id: u32, generated: &Brep, generated_id: u32) -> Option<AtlasPair> {
    source.validate_built().ok()?;
    generated.validate_built().ok()?;
    let seam = seamed_loop(source, source_id)?;
    let source_rim_errors = source_rim_bounds(source, source_id)?;
    let source_face = source.faces.get(source_id as usize)?;
    let generated_face = generated.faces.get(generated_id as usize)?;
    let Surface::Cylinder { frame: a, radius: ra } = &source_face.surface else { return None };
    let Surface::Cylinder { frame: b, radius: rb } = &generated_face.surface else { return None };
    let world_axis = seam.carrier.axis;
    // Compare the nominal cylinders exactly, ignoring only origin displacement along
    // their proved common world axis. Labels alone cannot identify the stored chart.
    if ra != rb || a.x_axis != b.x_axis || a.y_axis != b.y_axis || (0..3).any(|i| i != world_axis && a.origin[i] != b.origin[i]) {
        return None;
    }
    let source_layout = Layout::of(source_face)?;
    let generated_layout = Layout::of(generated_face)?;
    let generated_carrier = carrier_over(generated_face, generated_layout.domain(), generated.tolerance)?;
    if generated_carrier.axis != world_axis || generated_carrier.sweep_ccw != seam.carrier.sweep_ccw {
        return None;
    }
    let (source_chart, source_points) = source_layout.chart(&seam.carrier)?;
    let (generated_chart, generated_points) = generated_layout.chart(&generated_carrier)?;
    // The common angular coordinate is piecewise affine in each raw chart, mapping
    // paired knots exactly to the same integer. Its root is the proved source seam;
    // compare the generated net as stored, never rotating to a nearest cyclic match.
    // This is an exact repartition in the chosen coordinate, even when the raw knot
    // positions differ. All four closed cells are checked with the same local fraction.
    let mut planar_error: f64 = 0.0;
    for start in [0, 2, 4, 6] {
        let a = std::array::from_fn(|i| source_points[start + i]);
        let b = std::array::from_fn(|i| generated_points[start + i]);
        planar_error = planar_error.max(rim::coincident_span_error(a, b)?);
    }
    let pair_error = I::point(planar_error).add(I::point(source_chart.height_error))?.add(I::point(generated_chart.height_error))?.hi;
    let radius_floor = I::point(*ra).sub(I::point(source_chart.carrier_error.max(generated_chart.carrier_error)))?.lo;
    if !(pair_error < source.tolerance.min(generated.tolerance) && pair_error < radius_floor) {
        return None;
    }
    Some(AtlasPair {
        source: source_chart,
        generated: generated_chart,
        world_axis,
        pair_error,
        source_seam_error: seam.seam_error,
        source_rim_errors,
    })
}

struct Layout<'a> {
    angular_axis: usize,
    angular_knots: [f64; 5],
    axial_knots: [f64; 2],
    net: &'a [Vec<[f64; 4]>],
}

/// The generated chart on its own, without a source match or shell-side claim.
pub(super) fn generated_chart(face: &Face, tolerance: f64) -> Option<(Chart, usize)> {
    let layout = Layout::of(face)?;
    let carrier = carrier_over(face, layout.domain(), tolerance)?;
    Some((layout.chart(&carrier)?.0, carrier.axis))
}

impl<'a> Layout<'a> {
    fn of(face: &'a Face) -> Option<Self> {
        let Surface::RationalSpline { u_knots, v_knots, homogeneous } = face.parameters() else { return None };
        let parse = |angular: &[f64], axial: &[f64], angular_axis| {
            let &[a, _, _, b, _, c, _, d, _, e, _, _] = angular else { return None };
            let &[s, _, t, _] = axial else { return None };
            span_bounds(angular, axial, [quadratic_domain(angular)?, [s, t]])?;
            Some(Self { angular_axis, angular_knots: [a, b, c, d, e], axial_knots: [s, t], net: homogeneous.as_slice() })
        };
        parse(u_knots, v_knots, 0).or_else(|| parse(v_knots, u_knots, 1))
    }

    fn domain(&self) -> [[f64; 2]; 2] {
        let angular = [self.angular_knots[0], self.angular_knots[4]];
        if self.angular_axis == 0 { [angular, self.axial_knots] } else { [self.axial_knots, angular] }
    }

    // `carrier` proves the net shape, ruled structure and positive weights for this layout.
    fn chart(&self, carrier: &Carrier) -> Option<(Chart, [[f64; 4]; 9])> {
        let h = |a: usize, b: usize| if self.angular_axis == 0 { self.net[a][b] } else { self.net[b][a] };
        let reference = |end| {
            let p = h(0, end);
            I::point(p[carrier.axis]).div_pos(I::point(p[3]))
        };
        let reference = [reference(0)?, reference(1)?];
        let mut height_error: f64 = 0.0;
        for (r, [lo, hi]) in reference.into_iter().zip(carrier.axial) {
            height_error = height_error.max(I { lo, hi }.sub(r)?.abs_upper());
        }
        // Weights are identical across each axial pair, so at a fixed angle the
        // two end errors blend affinely along the generator, without enlargement.
        let axial_increases = carrier.axial[0][1] < carrier.axial[1][0];
        let natural_outward = (carrier.sweep_ccw == axial_increases) == (self.angular_axis == 0);
        let chart = Chart {
            angular_axis: self.angular_axis,
            angular_knots: self.angular_knots,
            axial_knots: self.axial_knots,
            reference_heights: reference.map(|x| [x.lo, x.hi]),
            height_error,
            natural_outward,
            carrier_error: carrier.radial_error,
        };
        let projected = std::array::from_fn(|i| {
            let mut p = h(i, 0);
            p[carrier.axis] = 0.0;
            p
        });
        Some((chart, projected))
    }
}
