//! Acoustic properties of the S2 material atoms the wash uses. Each value says where it comes from;
//! the footstep numbers are starting points for the footstep tuning session (T5).

/// How a material sounds when stepped on and how it absorbs sound.
#[derive(Clone, Copy, Debug)]
pub struct Acoustic {
    pub name: &'static str,
    /// Median grain size (m); 0 for solid rock.
    pub grain_m: f32,
    /// Stiffness from 0 (loose, compliant) to 1 (rock): sets the heel thud's pitch and length.
    pub stiffness: f32,
    /// Grain contact events per second at the peak of loading.
    pub events_per_s: f32,
    /// Centre frequency (Hz) and Q of the grain contact sound.
    pub grain_hz: f32,
    pub grain_q: f32,
    /// How much of the footstep is grain noise rather than heel thud (0 to 1).
    pub grain_mix: f32,
    /// Footstep sound pressure level at 1 m (dB SPL, RMS over the step).
    pub step_db_1m: f32,
    /// Random-incidence absorption coefficient at 500 Hz and 4 kHz.
    pub alpha: [f32; 2],
}

// Absorption: loose dry sand and silt are porous absorbers that rise with frequency (Attenborough's
// measurements on sand, about 0.1 to 0.3 at 500 Hz and 0.5 to 0.8 at 4 kHz); gravel is looser still
// at high frequency; rock faces and caliche are hard (0.02 to 0.05, as for unpainted concrete).
// Footstep levels: field recordings of walking at 1 m put soft sand near 45 dB, gravel near 60 dB
// and boots on rock near 55 dB (Farnell 2010 and Nordahl's footstep corpus give the same order).
pub const ACOUSTIC: &[Acoustic] = &[
    Acoustic {
        name: "sand",
        grain_m: 3e-4,
        stiffness: 0.12,
        events_per_s: 20000.0,
        grain_hz: 1600.0,
        grain_q: 0.8,
        grain_mix: 0.75,
        step_db_1m: 46.0,
        alpha: [0.2, 0.6],
    },
    Acoustic {
        name: "sandstone",
        grain_m: 0.0,
        stiffness: 1.0,
        events_per_s: 150.0,
        grain_hz: 5500.0,
        grain_q: 2.0,
        grain_mix: 0.25,
        step_db_1m: 55.0,
        alpha: [0.03, 0.06],
    },
    Acoustic {
        name: "basalt",
        grain_m: 0.0,
        stiffness: 1.0,
        events_per_s: 100.0,
        grain_hz: 6500.0,
        grain_q: 2.5,
        grain_mix: 0.2,
        step_db_1m: 56.0,
        alpha: [0.02, 0.04],
    },
    Acoustic {
        name: "grey18",
        grain_m: 0.0,
        stiffness: 0.9,
        events_per_s: 50.0,
        grain_hz: 5000.0,
        grain_q: 2.0,
        grain_mix: 0.1,
        step_db_1m: 54.0,
        alpha: [0.03, 0.05],
    },
    Acoustic {
        name: "shrub",
        grain_m: 4e-3,
        stiffness: 0.1,
        events_per_s: 900.0,
        grain_hz: 3800.0,
        grain_q: 3.0,
        grain_mix: 0.9,
        step_db_1m: 55.0,
        alpha: [0.1, 0.4],
    },
    Acoustic {
        name: "clay",
        grain_m: 2e-6,
        stiffness: 0.7,
        events_per_s: 300.0,
        grain_hz: 1500.0,
        grain_q: 1.5,
        grain_mix: 0.3,
        step_db_1m: 50.0,
        alpha: [0.05, 0.1],
    },
    Acoustic {
        name: "pavement",
        grain_m: 0.016,
        stiffness: 0.55,
        events_per_s: 500.0,
        grain_hz: 2900.0,
        grain_q: 5.0,
        grain_mix: 0.6,
        step_db_1m: 57.0,
        alpha: [0.15, 0.4],
    },
    Acoustic {
        name: "gravel",
        grain_m: 0.012,
        stiffness: 0.45,
        events_per_s: 1100.0,
        grain_hz: 3200.0,
        grain_q: 5.0,
        grain_mix: 0.8,
        step_db_1m: 60.0,
        alpha: [0.25, 0.55],
    },
    Acoustic {
        name: "silt",
        grain_m: 5e-5,
        stiffness: 0.2,
        events_per_s: 5000.0,
        grain_hz: 900.0,
        grain_q: 0.7,
        grain_mix: 0.55,
        step_db_1m: 43.0,
        alpha: [0.25, 0.7],
    },
    Acoustic {
        name: "caliche",
        grain_m: 2e-3,
        stiffness: 0.85,
        events_per_s: 2500.0,
        grain_hz: 2600.0,
        grain_q: 2.0,
        grain_mix: 0.5,
        step_db_1m: 54.0,
        alpha: [0.04, 0.08],
    },
    Acoustic {
        name: "debris_flow",
        grain_m: 8e-3,
        stiffness: 0.5,
        events_per_s: 1300.0,
        grain_hz: 2400.0,
        grain_q: 3.0,
        grain_mix: 0.65,
        step_db_1m: 56.0,
        alpha: [0.15, 0.4],
    },
    Acoustic {
        name: "varnished",
        grain_m: 0.0,
        stiffness: 1.0,
        events_per_s: 100.0,
        grain_hz: 6000.0,
        grain_q: 2.5,
        grain_mix: 0.2,
        step_db_1m: 56.0,
        alpha: [0.02, 0.04],
    },
    // Dry twigs and stems: brittle snaps, the loudest thing a foot meets here.
    Acoustic {
        name: "drift",
        grain_m: 4e-3,
        stiffness: 0.15,
        events_per_s: 700.0,
        grain_hz: 4200.0,
        grain_q: 4.0,
        grain_mix: 0.9,
        step_db_1m: 58.0,
        alpha: [0.1, 0.4],
    },
];

/// Acoustic properties for a material id (worldgen::MATERIALS order); unknown ids fall back to sand.
pub fn acoustic(id: u32) -> &'static Acoustic {
    let name = crate::worldgen::MATERIALS.get(id as usize).map(|m| m.0).unwrap_or("sand");
    by_name(name).unwrap_or(&ACOUSTIC[0])
}

pub fn by_name(name: &str) -> Option<&'static Acoustic> {
    ACOUSTIC.iter().find(|a| a.name == name)
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_world_material_has_acoustics() {
        for m in crate::worldgen::MATERIALS {
            assert!(super::by_name(m.0).is_some(), "{} has no acoustic properties", m.0);
        }
    }
}
