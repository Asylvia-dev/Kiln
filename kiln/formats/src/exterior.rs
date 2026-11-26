//! Native-unit data for the two installed exterior probes. A reference number is local to
//! its source game and plugin. The exterior supplies the world in which it is placed.

use std::collections::BTreeMap;
use std::error::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Morrowind,
    Oblivion,
}

impl Source {
    pub fn edition(self) -> &'static str {
        match self {
            Self::Morrowind => "Morrowind GOTY (Steam)",
            Self::Oblivion => "Oblivion Remastered (Steam, classic ObvData)",
        }
    }
}

pub struct Land {
    pub cell: (i32, i32),
    pub side: usize,
    /// Native height units, west to east in rows starting at the south edge.
    pub heights: Vec<f32>,
}

pub struct Landmark {
    pub reference: u32,
    pub base: String,
    pub model: String,
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub scale: f32,
    pub visual: Vec<[[f32; 3]; 3]>,
    pub collision_source: &'static str,
    /// Object-local XYZ, including transforms within the NIF, before the placement.
    pub collision: Vec<[[f32; 3]; 3]>,
}

pub struct Exterior {
    pub source: Source,
    pub world: String,
    pub plugin: &'static str,
    pub archive: &'static str,
    pub metres_per_unit: f32,
    pub cell_units: u32,
    pub lands: Vec<Land>,
    pub reference_count: usize,
    pub landmark: Landmark,
}

impl Exterior {
    /// Check the complete 3×3 neighbourhood and every sample on its twelve shared edges.
    pub fn report(&self) -> Result<(), Box<dyn Error>> {
        let land = &self.lands;
        let cells: BTreeMap<_, _> = land.iter().map(|l| (l.cell, l)).collect();
        if cells.len() != 9 || land.len() != 9 {
            return Err(format!(
                "expected nine distinct LANDs, found {} in {} records",
                cells.len(),
                land.len()
            )
            .into());
        }
        let side = land[0].side;
        if side < 2
            || land.iter().any(|l| {
                l.side != side
                    || side.checked_mul(side) != Some(l.heights.len())
                    || l.heights.iter().any(|h| !h.is_finite())
            })
        {
            return Err("invalid LAND grid dimensions or heights".into());
        }
        let mut seams = 0;
        let mut worst = 0f32;
        for (&(x, y), l) in &cells {
            if let Some(east) = cells.get(&(x + 1, y)) {
                for row in 0..side {
                    let i = row * side;
                    worst = worst.max((l.heights[i + side - 1] - east.heights[i]).abs());
                }
                seams += 1;
            }
            if let Some(north) = cells.get(&(x, y + 1)) {
                for col in 0..side {
                    worst = worst.max((l.heights[(side - 1) * side + col] - north.heights[col]).abs());
                }
                seams += 1;
            }
        }
        if seams != 12 || worst > 0.01 {
            return Err(format!("{seams}/12 shared LAND edges, worst gap {worst} game units").into());
        }
        let m = &self.landmark;
        // Independent inventory of the two Steam base-master neighbourhoods. A lost
        // persistent group or partial shape traversal can still produce plausible walls.
        let expected = match self.source {
            Source::Morrowind => (65, 1551, 0x0001_bd6a, 1980, 432),
            Source::Oblivion => (33, 828, 0x0018_1cba, 362, 100),
        };
        let found = (
            side,
            self.reference_count,
            m.reference,
            m.visual.len(),
            m.collision.len(),
        );
        if found != expected {
            return Err(format!("installed survey (grid side, refs, landmark, visual faces, solid faces): expected {expected:?}, found {found:?}").into());
        }
        if !m.scale.is_finite()
            || m.scale <= 0.0
            || !m.position.iter().chain(&m.rotation).all(|v| v.is_finite())
            || !m
                .collision
                .iter()
                .chain(&m.visual)
                .flatten()
                .flatten()
                .all(|v| v.is_finite())
        {
            return Err("missing or invalid placed landmark geometry".into());
        }
        println!(
            "{} | {} | {} + {}",
            self.source.edition(),
            self.world,
            self.plugin,
            self.archive
        );
        println!("PASS 9 LANDs of {side}×{side} heights, {seams} shared edges, worst gap {worst} units; {} placed references", self.reference_count);
        println!(
            "PASS ref {:08X} base {} at {:?} | {} | {} visual triangles, {} collision triangles ({})",
            m.reference,
            m.base,
            m.position,
            m.model,
            m.visual.len(),
            m.collision.len(),
            m.collision_source
        );
        Ok(())
    }
}
