//! Exact line/face hits on the face's own surface and trim (upstream `cb91ccbf43`, the
//! `face_line_hits` query): the SMLib face line intersection over the face's UV domain, every
//! single-value solution, each place once.

use solidcore::geom::extent2d::Extent2d;
use solidcore::geom::solution_array::{ObjectKind, SolutionObject, SolutionType};
use solidcore::topology::brep::p1 as brep_p1;
use solidcore::topology::face::{self as face, p4 as face_p4};
use solidcore::{Point3, Vec3};

use super::Body;
use crate::Result;

#[derive(Clone, Copy, Debug, PartialEq)]
struct LineSurface(Extent2d);

impl SolutionObject for LineSurface {
    fn kind(&self) -> ObjectKind {
        ObjectKind::Surface
    }
    fn natural_uv_domain(&self) -> Option<Extent2d> {
        Some(self.0)
    }
}

/// Where the whole line through `through` along `direction` meets face `face` within its trim:
/// `(signed parameter along direction, point)` pairs ordered along the line, each place once.
pub(crate) fn face_line_hits(body: &Body, face: usize, through: [f64; 3], direction: [f64; 3]) -> Result<Vec<(f64, [f64; 3])>> {
    let o = Point3::new(through[0], through[1], through[2]);
    let d = Vec3::new(direction[0], direction[1], direction[2]);
    if !(o.x.is_finite() && o.y.is_finite() && o.z.is_finite() && d.x.is_finite() && d.y.is_finite() && d.z.is_finite()) || d.length() == 0.0 {
        return Err(crate::Error::Argument);
    }
    super::with_body("face_line_hits", body, |k, b| {
        let Some(&f) = brep_p1::faces(b, None)?.get(face) else {
            return Err(solidcore::SolidError::invalid_input("face_line_hits", "the face index is not in the body"));
        };
        let Some(surface) = face::surface(b, f)? else {
            return Err(solidcore::SolidError::invalid_input("face_line_hits", "the face has no surface"));
        };
        let handle = LineSurface(surface.natural_uv_domain_with_nurb(k)?);
        let domain = face::uv_domain(b, f)?;
        let tolerance = face::tolerance(b, f)?;
        let solutions = face_p4::global_line_intersect(k, b, f, handle, &domain, o, d, None, false, tolerance)?;
        let mut hits = Vec::new();
        for s in solutions.as_slice() {
            if s.solution_type != SolutionType::SingleValue {
                continue;
            }
            let parameter = s.start.param(0)?;
            let point = o + d * parameter;
            hits.push((parameter, [point.x, point.y, point.z]));
        }
        hits.sort_by(|a, b| a.0.total_cmp(&b.0));
        hits.dedup_by(|later, kept| {
            let l = Vec3::new(later.1[0], later.1[1], later.1[2]);
            let k = Vec3::new(kept.1[0], kept.1[1], kept.1[2]);
            l.distance(k) <= tolerance
        });
        Ok(hits)
    })
}
