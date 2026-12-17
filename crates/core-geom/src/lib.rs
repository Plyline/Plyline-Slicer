// SPDX-License-Identifier: AGPL-3.0-or-later
//! Podstawowa geometria.
//!
//! - 3D (siatki): `f64` w milimetrach.
//! - 2D (warstwy, ścieżki): współrzędne całkowite `i64` w nanometrach
//!   (`SCALE` jednostek na 1 mm), jak w PrusaSlicer/Clipper: operacje boolowskie
//!   i offsety są wtedy dokładne i deterministyczne.

pub mod clip;

use std::ops::{Add, Mul, Neg, Sub};

/// Jednostki całkowite na 1 mm (1 jednostka = 1 nm).
pub const SCALE: f64 = 1_000_000.0;

pub type Coord = i64;

#[inline]
pub fn scaled(mm: f64) -> Coord {
    (mm * SCALE).round() as Coord
}

#[inline]
pub fn unscaled(c: Coord) -> f64 {
    c as f64 / SCALE
}

// ---------------------------------------------------------------- 3D

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Vec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Vec3 {
    pub const ZERO: Vec3 = Vec3 { x: 0.0, y: 0.0, z: 0.0 };

    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        Vec3 { x, y, z }
    }
    pub fn dot(self, o: Vec3) -> f64 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    pub fn cross(self, o: Vec3) -> Vec3 {
        Vec3::new(self.y * o.z - self.z * o.y, self.z * o.x - self.x * o.z, self.x * o.y - self.y * o.x)
    }
    pub fn length(self) -> f64 {
        self.dot(self).sqrt()
    }
    pub fn min(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x.min(o.x), self.y.min(o.y), self.z.min(o.z))
    }
    pub fn max(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x.max(o.x), self.y.max(o.y), self.z.max(o.z))
    }
}

impl Add for Vec3 {
    type Output = Vec3;
    fn add(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}
impl Sub for Vec3 {
    type Output = Vec3;
    fn sub(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}
impl Mul<f64> for Vec3 {
    type Output = Vec3;
    fn mul(self, s: f64) -> Vec3 {
        Vec3::new(self.x * s, self.y * s, self.z * s)
    }
}
impl Neg for Vec3 {
    type Output = Vec3;
    fn neg(self) -> Vec3 {
        Vec3::new(-self.x, -self.y, -self.z)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoundingBox3 {
    pub min: Vec3,
    pub max: Vec3,
}

impl BoundingBox3 {
    pub fn from_points(points: impl IntoIterator<Item = Vec3>) -> Option<Self> {
        let mut it = points.into_iter();
        let first = it.next()?;
        Some(it.fold(BoundingBox3 { min: first, max: first }, |b, p| BoundingBox3 {
            min: b.min.min(p),
            max: b.max.max(p),
        }))
    }
    pub fn size(&self) -> Vec3 {
        self.max - self.min
    }
    pub fn center(&self) -> Vec3 {
        (self.min + self.max) * 0.5
    }
}

// ---------------------------------------------------------------- 2D

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Point {
    pub x: Coord,
    pub y: Coord,
}

impl Point {
    pub const fn new(x: Coord, y: Coord) -> Self {
        Point { x, y }
    }
    pub fn from_mm(x: f64, y: f64) -> Self {
        Point::new(scaled(x), scaled(y))
    }
    /// Iloczyn wektorowy (z) – w i128, bez przepełnień.
    pub fn cross(self, o: Point) -> i128 {
        self.x as i128 * o.y as i128 - self.y as i128 * o.x as i128
    }
    pub fn distance_to(self, o: Point) -> f64 {
        let dx = (self.x - o.x) as f64;
        let dy = (self.y - o.y) as f64;
        (dx * dx + dy * dy).sqrt()
    }
}

impl Add for Point {
    type Output = Point;
    fn add(self, o: Point) -> Point {
        Point::new(self.x + o.x, self.y + o.y)
    }
}
impl Sub for Point {
    type Output = Point;
    fn sub(self, o: Point) -> Point {
        Point::new(self.x - o.x, self.y - o.y)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoundingBox2 {
    pub min: Point,
    pub max: Point,
}

impl BoundingBox2 {
    pub fn from_points(points: impl IntoIterator<Item = Point>) -> Option<Self> {
        let mut it = points.into_iter();
        let first = it.next()?;
        Some(it.fold(BoundingBox2 { min: first, max: first }, |b, p| BoundingBox2 {
            min: Point::new(b.min.x.min(p.x), b.min.y.min(p.y)),
            max: Point::new(b.max.x.max(p.x), b.max.y.max(p.y)),
        }))
    }
    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.min.x && p.x <= self.max.x && p.y >= self.min.y && p.y <= self.max.y
    }
}

/// Zamknięty wielokąt (ostatni punkt łączy się z pierwszym).
/// Kontur zewnętrzny: przeciwnie do ruchu wskazówek zegara (CCW), dziura: CW.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Polygon {
    pub points: Vec<Point>,
}

impl Polygon {
    pub fn new(points: Vec<Point>) -> Self {
        Polygon { points }
    }

    /// Podwojone pole ze znakiem (dodatnie dla CCW), dokładne w i128.
    pub fn signed_area2(&self) -> i128 {
        let n = self.points.len();
        (0..n).map(|i| self.points[i].cross(self.points[(i + 1) % n])).sum()
    }

    /// Pole w mm² (ze znakiem).
    pub fn area_mm2(&self) -> f64 {
        self.signed_area2() as f64 / 2.0 / (SCALE * SCALE)
    }

    pub fn is_ccw(&self) -> bool {
        self.signed_area2() > 0
    }

    pub fn reverse(&mut self) {
        self.points.reverse();
    }

    /// Obwód w mm.
    pub fn perimeter_mm(&self) -> f64 {
        let n = self.points.len();
        if n < 2 {
            return 0.0;
        }
        (0..n).map(|i| self.points[i].distance_to(self.points[(i + 1) % n])).sum::<f64>() / SCALE
    }

    /// Czy punkt leży na którejś krawędzi.
    pub fn on_edge(&self, p: Point) -> bool {
        let n = self.points.len();
        (0..n).any(|i| {
            let (a, b) = (self.points[i], self.points[(i + 1) % n]);
            (b - a).cross(p - a) == 0
                && p.x >= a.x.min(b.x)
                && p.x <= a.x.max(b.x)
                && p.y >= a.y.min(b.y)
                && p.y <= a.y.max(b.y)
        })
    }

    /// Test punktu w wielokącie (reguła even-odd). Punkty na krawędzi: true.
    pub fn contains(&self, p: Point) -> bool {
        if self.on_edge(p) {
            return true;
        }
        let n = self.points.len();
        let mut inside = false;
        let mut j = n.wrapping_sub(1);
        for i in 0..n {
            let (a, b) = (self.points[i], self.points[j]);
            if (a.y > p.y) != (b.y > p.y) {
                // x przecięcia porównywany bez dzielenia (i128).
                let lhs = (p.x - a.x) as i128 * (b.y - a.y) as i128;
                let rhs = (b.x - a.x) as i128 * (p.y - a.y) as i128;
                if (b.y > a.y && lhs < rhs) || (b.y < a.y && lhs > rhs) {
                    inside = !inside;
                }
            }
            j = i;
        }
        inside
    }

    pub fn bounding_box(&self) -> Option<BoundingBox2> {
        BoundingBox2::from_points(self.points.iter().copied())
    }
}

/// Otwarta łamana (np. linia wypełnienia).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Polyline {
    pub points: Vec<Point>,
}

impl Polyline {
    pub fn new(points: Vec<Point>) -> Self {
        Polyline { points }
    }

    pub fn length_mm(&self) -> f64 {
        self.points.windows(2).map(|w| w[0].distance_to(w[1])).sum::<f64>() / SCALE
    }

    pub fn first(&self) -> Option<Point> {
        self.points.first().copied()
    }

    pub fn last(&self) -> Option<Point> {
        self.points.last().copied()
    }

    pub fn reverse(&mut self) {
        self.points.reverse();
    }
}

/// Otoczka wypukła punktów (algorytm monotonicznego łańcucha), przeciwnie do ruchu wskazówek
/// zegara; mniej niż 3 różne punkty – pusty wielokąt.
pub fn convex_hull(points: impl IntoIterator<Item = Point>) -> Polygon {
    let mut pts: Vec<Point> = points.into_iter().collect();
    pts.sort_by_key(|p| (p.x, p.y));
    pts.dedup();
    if pts.len() < 3 {
        return Polygon::new(Vec::new());
    }
    let turn = |o: Point, a: Point, b: Point| (a - o).cross(b - o);
    let mut hull: Vec<Point> = Vec::with_capacity(pts.len() * 2);
    for pass in 0..2 {
        let start = hull.len();
        let iter: Box<dyn Iterator<Item = &Point>> =
            if pass == 0 { Box::new(pts.iter()) } else { Box::new(pts.iter().rev()) };
        for &p in iter {
            while hull.len() >= start + 2 && turn(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0 {
                hull.pop();
            }
            hull.push(p);
        }
        hull.pop();
    }
    if hull.len() < 3 {
        hull.clear();
    }
    Polygon::new(hull)
}

/// Obrót punktu wokół początku układu o kąt w radianach (z zaokrągleniem).
pub fn rotate(p: Point, angle: f64) -> Point {
    let (s, c) = angle.sin_cos();
    let (x, y) = (p.x as f64, p.y as f64);
    Point::new((x * c - y * s).round() as Coord, (x * s + y * c).round() as Coord)
}

/// Wielokąt z dziurami (wyspa na warstwie).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ExPolygon {
    pub contour: Polygon,
    pub holes: Vec<Polygon>,
}

impl ExPolygon {
    pub fn area_mm2(&self) -> f64 {
        self.contour.area_mm2().abs() - self.holes.iter().map(|h| h.area_mm2().abs()).sum::<f64>()
    }

    pub fn contains(&self, p: Point) -> bool {
        // Brzeg dziury należy do wyspy.
        self.contour.contains(p) && !self.holes.iter().any(|h| h.contains(p) && !h.on_edge(p))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(x: f64, y: f64, size: f64) -> Polygon {
        Polygon::new(vec![
            Point::from_mm(x, y),
            Point::from_mm(x + size, y),
            Point::from_mm(x + size, y + size),
            Point::from_mm(x, y + size),
        ])
    }

    #[test]
    fn scaling_round_trip() {
        assert_eq!(scaled(0.4), 400_000);
        assert!((unscaled(scaled(123.456789)) - 123.456789).abs() < 1e-6);
    }

    #[test]
    fn polygon_area_and_orientation() {
        let mut sq = square(0.0, 0.0, 10.0);
        assert!((sq.area_mm2() - 100.0).abs() < 1e-9);
        assert!(sq.is_ccw());
        sq.reverse();
        assert!(!sq.is_ccw());
        assert!((sq.perimeter_mm() - 40.0).abs() < 1e-9);
    }

    #[test]
    fn large_coordinates_do_not_overflow() {
        // Stół 2 m × 2 m w nanometrach.
        let sq = square(0.0, 0.0, 2000.0);
        assert!((sq.area_mm2() - 4_000_000.0).abs() < 1e-3);
    }

    #[test]
    fn point_in_polygon() {
        let sq = square(0.0, 0.0, 10.0);
        assert!(sq.contains(Point::from_mm(5.0, 5.0)));
        assert!(sq.contains(Point::from_mm(0.0, 5.0)), "na krawędzi");
        assert!(!sq.contains(Point::from_mm(11.0, 5.0)));
        let ex = ExPolygon { contour: square(0.0, 0.0, 10.0), holes: vec![square(4.0, 4.0, 2.0)] };
        assert!(!ex.contains(Point::from_mm(5.0, 5.0)));
        assert!(ex.contains(Point::from_mm(1.0, 1.0)));
        assert!((ex.area_mm2() - 96.0).abs() < 1e-9);
    }

    #[test]
    fn vec3_ops() {
        let a = Vec3::new(1.0, 0.0, 0.0);
        let b = Vec3::new(0.0, 1.0, 0.0);
        assert_eq!(a.cross(b), Vec3::new(0.0, 0.0, 1.0));
        let bb = BoundingBox3::from_points([a, b, Vec3::new(-1.0, 2.0, 3.0)]).unwrap();
        assert_eq!(bb.size(), Vec3::new(2.0, 2.0, 3.0));
    }
}
