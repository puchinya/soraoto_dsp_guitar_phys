//! Electric guitars up to the jack: strings over frets, magnetic pickups, and the circuit with volume, tone and cable.
//! The output is dry and mono on both channels; amplifier, cabinet and effects belong to what follows.
#![cfg_attr(not(test), no_std)]

pub mod profile;

use plucked_string_core::allocator::StringAllocator;
use plucked_string_core::body_modes::BodyModes;
use plucked_string_core::dynamics::soft_ceil;
use plucked_string_core::event::PlayEvent;
use plucked_string_core::math::{abs_f32, clamp, floor_f32, Rng};
use plucked_string_core::pickup::{PickupCircuit, Poles};
use plucked_string_core::player::{Hands, Note, StringPlayer};
use plucked_string_core::simd::F32x4;
use profile::{profile, string_spec, ElectricGuitarProfile, Model, StringSet, FRETS, MAX_PICKUPS, STANDARD_TUNING, STRING_COUNT};

/// Slots of a string: down to 47 Hz at 192 kHz.
const LEN: usize = 4096;
/// Strings in groups of four lanes.
const GROUPS: usize = STRING_COUNT.div_ceil(4);

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum ElectricGuitarParamId {
    MasterGain = 1,
    /// See [`Model`].
    Model = 2,
    /// See [`StringSet`].
    Strings = 3,
    Capo = 4,
    /// 0 is the bridge pickup, 1 the neck pickup; between them are the other positions of the switch.
    Pickup = 5,
    Volume = 6,
    Tone = 7,
    PickPosition = 8,
    PickHardness = 9,
    PickNoise = 10,
    FingerMix = 11,
    FretBuzz = 12,
    SqueakLevel = 13,
    StringDamping = 14,
    Inharmonicity = 15,
    PalmMuteDepth = 16,
    PitchGlide = 17,
    SympatheticLevel = 18,
    TuningDrift = 19,
    BodyResonance = 20,
    VibratoRate = 21,
    VibratoDepth = 22,
}

impl ElectricGuitarParamId {
    pub const ALL: [Self; 22] = [
        Self::MasterGain, Self::Model, Self::Strings, Self::Capo, Self::Pickup, Self::Volume, Self::Tone, Self::PickPosition,
        Self::PickHardness, Self::PickNoise, Self::FingerMix, Self::FretBuzz, Self::SqueakLevel, Self::StringDamping,
        Self::Inharmonicity, Self::PalmMuteDepth, Self::PitchGlide, Self::SympatheticLevel, Self::TuningDrift, Self::BodyResonance,
        Self::VibratoRate, Self::VibratoDepth,
    ];

    pub fn from_u32(id: u32) -> Option<Self> {
        Self::ALL.get((id as usize).wrapping_sub(1)).copied()
    }

    /// Lowest, highest and first value.
    pub fn range(self) -> (f32, f32, f32) {
        match self {
            Self::MasterGain => (0.0, 2.0, 0.72),
            Self::Model => (0.0, 3.0, 0.0),
            Self::Strings => (0.0, 1.0, 0.0),
            Self::Capo => (0.0, 12.0, 0.0),
            Self::Pickup => (0.0, 1.0, 1.0),
            Self::Volume | Self::Tone => (0.0, 1.0, 1.0),
            Self::PickPosition => (0.03, 0.45, 0.13),
            Self::PickHardness => (0.0, 1.0, 0.6),
            Self::PickNoise => (0.0, 1.0, 0.35),
            Self::FingerMix => (0.0, 1.0, 0.0),
            Self::FretBuzz => (0.0, 1.0, 0.3),
            Self::SqueakLevel => (0.0, 1.0, 0.3),
            Self::StringDamping => (0.0, 1.0, 0.3),
            Self::Inharmonicity => (0.0, 1.0, 0.5),
            Self::PalmMuteDepth => (0.0, 1.0, 0.7),
            Self::PitchGlide => (0.0, 1.0, 0.5),
            Self::SympatheticLevel => (0.0, 1.0, 0.3),
            Self::TuningDrift => (0.0, 15.0, 1.5),
            Self::BodyResonance => (0.0, 1.0, 0.5),
            Self::VibratoRate => (0.1, 12.0, 5.2),
            Self::VibratoDepth => (0.0, 100.0, 22.0),
        }
    }
}

#[derive(Copy, Clone)]
struct Coil {
    pickup: usize,
    distance_m: f32,
}

pub struct ElectricGuitarEngine {
    sample_rate: f32,
    values: [f32; ElectricGuitarParamId::ALL.len()],
    tuning: [f32; STRING_COUNT],
    profile: &'static ElectricGuitarProfile,
    players: [StringPlayer<LEN>; STRING_COUNT],
    allocator: StringAllocator<STRING_COUNT>,
    modes: BodyModes,
    poles: [[Poles; GROUPS]; MAX_PICKUPS],
    /// How strongly each string works on the pickups.
    magnetism: [[f32; 4]; GROUPS],
    /// Part of each pickup now, and where the switch takes it.
    mix: [f32; MAX_PICKUPS],
    mix_target: [f32; MAX_PICKUPS],
    circuit: PickupCircuit,
    circuit_stale: bool,
    gain: f32,
    bridge_speed: f32,
    palm_mute: f32,
    let_ring: f32,
    damper: f32,
    pick_position: Option<f32>,
    rng: Rng,
}

impl ElectricGuitarEngine {
    pub fn new(model: Model) -> Self {
        let p = profile(model);
        let mut values = [0.0; ElectricGuitarParamId::ALL.len()];
        for (v, id) in values.iter_mut().zip(ElectricGuitarParamId::ALL) {
            *v = id.range().2;
        }
        values[ElectricGuitarParamId::Model as usize - 1] = model as i32 as f32;
        let mut e = Self {
            sample_rate: 48_000.0,
            values,
            tuning: STANDARD_TUNING,
            profile: p,
            players: core::array::from_fn(|s| {
                let (spec, roughness) = string_spec(p, StringSet::NickelRound, s, 1.0, 1.0, 0.3);
                StringPlayer::new(spec, roughness)
            }),
            allocator: StringAllocator::new(),
            modes: BodyModes::new(),
            poles: [[Poles::new(); GROUPS]; MAX_PICKUPS],
            magnetism: [[0.0; 4]; GROUPS],
            mix: [0.0; MAX_PICKUPS],
            mix_target: [0.0; MAX_PICKUPS],
            circuit: PickupCircuit::new(),
            circuit_stale: true,
            gain: 0.0,
            bridge_speed: 0.0,
            palm_mute: 0.0,
            let_ring: 0.0,
            damper: 0.0,
            pick_position: None,
            rng: Rng::new(0x5eed_e1ec),
        };
        e.prepare(48_000.0);
        e
    }

    fn get(&self, id: ElectricGuitarParamId) -> f32 {
        self.values[id as usize - 1]
    }

    pub fn param(&self, id: ElectricGuitarParamId) -> f32 {
        self.get(id)
    }

    /// Model, strings and what belongs to the strings themselves silence the guitar; everything else can change while it sounds.
    pub fn set_param(&mut self, id: ElectricGuitarParamId, value: f32) {
        use ElectricGuitarParamId as P;
        let (lo, hi, first) = id.range();
        let mut v = if value.is_finite() { clamp(value, lo, hi) } else { first };
        if matches!(id, P::Model | P::Strings | P::Capo) {
            v = floor_f32(v + 0.5);
        }
        if v == self.get(id) {
            return;
        }
        self.values[id as usize - 1] = v;
        match id {
            P::Model | P::Strings | P::FretBuzz | P::StringDamping | P::Inharmonicity | P::PitchGlide => self.string_up(),
            P::BodyResonance => self.tune_body(),
            P::Pickup => self.turn_switch(),
            P::Volume | P::Tone => self.circuit_stale = true,
            _ => {}
        }
    }

    /// Open pitches of string 1 (the highest), string 2, ... without the capo.
    pub fn set_tuning(&mut self, open_midi: [f32; STRING_COUNT]) {
        self.tuning = open_midi.map(|p| clamp(p, 30.0, 76.0));
    }

    pub fn prepare(&mut self, sample_rate: f32) {
        self.sample_rate = clamp(sample_rate, 22_050.0, 192_000.0);
        self.string_up();
    }

    fn string_up(&mut self) {
        use ElectricGuitarParamId as P;
        self.profile = profile(Model::from_index(self.get(P::Model) as i32));
        let set = if self.get(P::Strings) >= 0.5 { StringSet::Flat } else { StringSet::NickelRound };
        for s in 0..STRING_COUNT {
            let damping = 0.55 + 1.5 * self.get(P::StringDamping);
            let (mut spec, roughness) = string_spec(self.profile, set, s, damping, 2.0 * self.get(P::Inharmonicity), self.get(P::FretBuzz));
            spec.elasticity *= 2.0 * self.get(P::PitchGlide);
            self.magnetism[s / 4][s % 4] = profile::magnetism(spec.mass_kg_per_m);
            self.players[s] = StringPlayer::new(spec, roughness);
            self.players[s].prepare(self.sample_rate);
        }
        for (poles, p) in self.poles.iter_mut().zip(self.profile.pickups) {
            for group in poles {
                group.prepare(&p.pole, self.sample_rate);
            }
        }
        self.tune_body();
        self.turn_switch();
        self.reset();
    }

    pub fn reset(&mut self) {
        for p in &mut self.players {
            p.reset();
        }
        for p in self.poles.iter_mut().flatten() {
            p.reset();
        }
        self.allocator.reset();
        self.modes.reset();
        self.circuit.reset();
        self.mix = self.mix_target;
        self.gain = self.get(ElectricGuitarParamId::MasterGain);
        self.bridge_speed = 0.0;
        (self.palm_mute, self.let_ring, self.damper, self.pick_position) = (0.0, 0.0, 0.0, None);
    }

    fn tune_body(&mut self) {
        self.modes.tune(&self.profile.modes, 2.0 * self.get(ElectricGuitarParamId::BodyResonance), self.sample_rate);
    }

    fn turn_switch(&mut self) {
        let last = self.profile.switch.len() - 1;
        let at = floor_f32(self.get(ElectricGuitarParamId::Pickup) * last as f32 + 0.5) as usize;
        self.mix_target = self.profile.switch[at.min(last)];
        self.circuit_stale = true;
    }

    fn wire_circuit(&mut self) {
        let mut on = self.profile.pickups.iter().zip(self.mix_target).filter(|(_, m)| *m > 0.0).map(|(p, _)| p.coil);
        let Some(first) = on.next() else { return };
        let coil = on.fold(first, |a, b| a.beside(&b));
        // The ear hears a control that turns evenly in decibels: an audio taper.
        let taper = |v: f32| if v >= 1.0 { 1.0 } else { 0.35 * v + 0.65 * v * v * v };
        let (volume, tone) = (self.get(ElectricGuitarParamId::Volume), self.get(ElectricGuitarParamId::Tone));
        self.circuit.set(&coil, &self.profile.controls, taper(volume), taper(tone), self.sample_rate);
        self.circuit_stale = false;
    }

    /// Open pitches of the strings, with the capo.
    pub fn open_midi(&self) -> [f32; STRING_COUNT] {
        let capo = self.get(ElectricGuitarParamId::Capo);
        self.tuning.map(|p| p + capo)
    }

    /// True while a string still moves.
    pub fn is_sounding(&self) -> bool {
        self.players.iter().any(|p| p.string.is_awake())
    }

    fn hands(&self) -> Hands {
        use ElectricGuitarParamId as P;
        let position = self.pick_position.unwrap_or(self.get(P::PickPosition));
        Hands {
            force_n: 1.9,
            pluck_m: position * self.profile.scale_m,
            pick_hardness: self.get(P::PickHardness),
            pick_noise: self.get(P::PickNoise),
            finger_mix: self.get(P::FingerMix),
            palm_mute: self.get(P::PalmMuteDepth),
            palm_mute_always: self.palm_mute * self.get(P::PalmMuteDepth),
            let_ring: self.let_ring,
            vibrato_hz: self.get(P::VibratoRate),
            vibrato_cents: self.get(P::VibratoDepth),
            tuning_drift_cents: self.get(P::TuningDrift),
            squeak: self.get(P::SqueakLevel),
            idle_mute: 1.0 - self.get(P::SympatheticLevel),
        }
    }

    pub fn handle_event(&mut self, event: PlayEvent) {
        match event {
            PlayEvent::NoteOn { event_id, pitch_semitones, velocity, articulation, string, fret, pick_direction, harmonic_node } => {
                let open = self.open_midi();
                let capo = self.get(ElectricGuitarParamId::Capo);
                let highest = FRETS - capo as i32;
                let wanted = Note::string_pitch(pitch_semitones, articulation, harmonic_node);
                let (s, fret) = match string {
                    Some(n) if (1..=STRING_COUNT as u8).contains(&n) => {
                        let s = n as usize - 1;
                        let fret = fret.unwrap_or(floor_f32(wanted - open[s] + 0.5) as i32).clamp(0, highest);
                        self.allocator.record_fret(s, fret);
                        (s, fret)
                    }
                    _ => {
                        let same = |p: &StringPlayer<LEN>| p.event_id() == event_id && event_id != 0 && p.string.is_awake();
                        // A legato note goes on where its event sounds.
                        match self.players.iter().position(same).filter(|s| wanted >= open[*s] - 0.5 && wanted <= open[*s] + highest as f32 + 0.5) {
                            Some(s) => (s, floor_f32(wanted - open[s] + 0.5) as i32),
                            None => {
                                let busy = self.players.iter().enumerate().fold(0, |m, (s, p)| m | (p.is_busy() as u32) << s);
                                self.allocator.choose_poly_fallback(wanted, &open, busy, highest)
                            }
                        }
                    }
                };
                let note = Note {
                    event_id,
                    pitch: pitch_semitones,
                    stop: fret as f32 + capo,
                    velocity,
                    articulation,
                    direction: pick_direction,
                    harmonic_node,
                };
                let hands = self.hands();
                self.players[s].start(&note, &hands, &mut self.rng);
            }
            PlayEvent::NoteOff { event_id, release_velocity } => {
                let hands = self.hands();
                for p in self.players.iter_mut().filter(|p| event_id != 0 && p.event_id() == event_id) {
                    p.release(release_velocity, &hands);
                }
            }
            PlayEvent::PitchBend { event_id, .. } | PlayEvent::Pressure { event_id, .. } | PlayEvent::Vibrato { event_id, .. } => {
                for p in self.players.iter_mut().filter(|p| event_id != 0 && p.event_id() == event_id) {
                    p.express(&event);
                }
            }
            PlayEvent::Timbre { value, .. } | PlayEvent::ControllerPickPosition(value) => {
                self.pick_position = Some(0.04 + 0.41 * clamp(value, 0.0, 1.0));
            }
            // The tone control is on the guitar, not on a string.
            PlayEvent::Brightness { value, .. } => self.set_param(ElectricGuitarParamId::Tone, value),
            PlayEvent::ControllerPalmMute(v) => self.palm_mute = clamp(v, 0.0, 1.0),
            PlayEvent::ControllerLetRing(v) => self.let_ring = clamp(v, 0.0, 1.0),
            PlayEvent::ControllerDamper(v) => {
                if v >= 0.5 && self.damper < 0.5 {
                    for p in &mut self.players {
                        p.stop_hard();
                    }
                }
                self.damper = v;
            }
        }
    }

    pub fn process_block(&mut self, out_l: &mut [f32], out_r: &mut [f32]) {
        if self.circuit_stale {
            self.wire_circuit();
        }
        let hands = self.hands();
        let master = self.get(ElectricGuitarParamId::MasterGain);
        let follow = 1.0 - plucked_string_core::math::exp_f32(-1.0 / (0.005 * self.sample_rate));

        // The coils that are heard, or were a moment ago.
        let mut coils = [Coil { pickup: 0, distance_m: 0.0 }; 2 * MAX_PICKUPS];
        let mut count = 0;
        for (i, p) in self.profile.pickups.iter().enumerate() {
            if self.mix_target[i] == 0.0 && self.mix[i] < 1e-4 {
                self.mix[i] = 0.0;
                continue;
            }
            for side in if p.coil_spacing_m > 0.0 { &[-0.5f32, 0.5][..] } else { &[0.0][..] } {
                coils[count] = Coil { pickup: i, distance_m: p.distance_m + side * p.coil_spacing_m };
                count += 1;
            }
        }
        let coils = &coils[..count];

        for (l, r) in out_l.iter_mut().zip(out_r.iter_mut()) {
            // Speeds over each pickup: groups of four strings.
            let mut vy = [[[0.0f32; 4]; GROUPS]; MAX_PICKUPS];
            let mut vx = [[[0.0f32; 4]; GROUPS]; MAX_PICKUPS];
            let mut force = 0.0;
            // The bridge moves little along the top.
            let bridge = [self.bridge_speed, 0.25 * self.bridge_speed];
            for (s, player) in self.players.iter_mut().enumerate() {
                let f = player.tick(bridge, &hands, &mut self.rng);
                if !player.string.is_awake() {
                    continue;
                }
                force += f[0] + 0.25 * f[1];
                for c in coils {
                    let v = player.string.speed_at(c.distance_m);
                    vy[c.pickup][s / 4][s % 4] += v[0];
                    vx[c.pickup][s / 4][s % 4] += v[1];
                }
            }
            self.bridge_speed = self.modes.process(force);

            let mut voltage = 0.0;
            for (i, p) in self.profile.pickups.iter().enumerate() {
                self.mix[i] += (self.mix_target[i] - self.mix[i]) * follow;
                if self.mix[i] < 1e-5 {
                    continue;
                }
                // Coils of a humbucker add up; the place of the string over them is their mean.
                let coils = if p.coil_spacing_m > 0.0 { 2.0 } else { 1.0 };
                let mean = F32x4::splat(1.0 / coils);
                let top = F32x4::splat(self.profile.top_motion * self.bridge_speed);
                let mut sum = F32x4::splat(0.0);
                for g in 0..GROUPS {
                    sum = sum + F32x4::load(&self.magnetism[g]) * self.poles[i][g].process(F32x4::load(&vy[i][g]) * mean - top, F32x4::load(&vx[i][g]) * mean);
                }
                voltage += self.mix[i] * p.gain * coils * sum.sum();
            }
            self.gain += (master - self.gain) * follow;
            // `LEVEL` puts a hard strum near the level of the acoustic guitar.
            const LEVEL: f32 = 0.10;
            let out = soft_ceil(self.circuit.process(voltage) * self.gain * LEVEL);
            *l = out;
            *r = out;
        }
        if self.bridge_speed != 0.0 && abs_f32(self.bridge_speed) < 1e-9 && !self.is_sounding() {
            self.bridge_speed = 0.0;
            self.modes.reset();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use plucked_string_core::math::midi_to_hz;
    use plucked_string_core::string_wg::{Articulation, PickDirection};
    use ElectricGuitarParamId as P;

    fn engine(model: Model, sr: f32) -> Box<ElectricGuitarEngine> {
        let mut e = Box::new(ElectricGuitarEngine::new(model));
        e.set_param(P::TuningDrift, 0.0);
        e.set_param(P::PickNoise, 0.0);
        e.prepare(sr);
        e
    }

    fn on(id: u64, pitch: f32, velocity: f32, string: Option<u8>) -> PlayEvent {
        PlayEvent::NoteOn {
            event_id: id, pitch_semitones: pitch, velocity, articulation: Articulation::Normal, string, fret: None,
            pick_direction: PickDirection::Down, harmonic_node: 0,
        }
    }

    fn run(e: &mut ElectricGuitarEngine, sec: f32) -> Vec<f32> {
        let mut out = vec![0.0; (sec * e.sample_rate) as usize];
        let mut other = [0.0; 128];
        for block in out.chunks_mut(128) {
            let n = block.len();
            e.process_block(block, &mut other[..n]);
            assert_eq!(block, &other[..n]);
        }
        assert!(out.iter().all(|v| v.is_finite() && v.abs() < 1.0));
        out
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
    }

    fn phase(x: &[f32], f: f64, sr: f64) -> f64 {
        let (mut re, mut im) = (0.0, 0.0);
        for (n, v) in x.iter().enumerate() {
            let win = 0.5 - 0.5 * (std::f64::consts::TAU * n as f64 / x.len() as f64).cos();
            let w = std::f64::consts::TAU * f * n as f64 / sr;
            re += win * *v as f64 * w.cos();
            im -= win * *v as f64 * w.sin();
        }
        im.atan2(re)
    }

    fn check_range(sr: f32) {
        for model in Model::ALL {
            // Every string: open, in the middle and at the last fret.
            for (s, open) in STANDARD_TUNING.into_iter().enumerate() {
                for fret in [0.0, 7.0, 22.0] {
                    let mut e = engine(model, sr);
                    let f = midi_to_hz(open + fret) as f64;
                    e.handle_event(on(1, open + fret, 0.25, Some(s as u8 + 1)));
                    run(&mut e, 0.25);
                    let hop = (0.05 * sr as f64 * f).floor() / f;
                    let n = (0.2 * sr) as usize;
                    let x = run(&mut e, 0.3);
                    let shift = hop.round() as usize;
                    let turned = phase(&x[shift..shift + n], f, sr as f64) - phase(&x[..n], f, sr as f64)
                        - std::f64::consts::TAU * f * shift as f64 / sr as f64;
                    let turned = (turned / std::f64::consts::TAU + 0.5).rem_euclid(1.0) - 0.5;
                    let cents = 1200.0 * (1.0 + turned * sr as f64 / shift as f64 / f).log2();
                    assert!(cents.abs() < 5.0, "{model:?} string {} fret {fret} at {sr}: {cents} cents", s + 1);
                }
            }
        }
    }
    #[test]
    fn in_tune_at_44k() { check_range(44_100.0); }
    #[test]
    fn in_tune_at_48k() { check_range(48_000.0); }
    #[test]
    fn in_tune_at_96k() { check_range(96_000.0); }

    #[test]
    fn six_hard_notes_stay_finite_and_fall_asleep_after_the_release() {
        for sr in [44_100.0, 48_000.0, 96_000.0] {
            for model in Model::ALL {
                let mut e = engine(model, sr);
                for hit in 0..4 {
                    for (s, open) in STANDARD_TUNING.into_iter().enumerate() {
                        e.handle_event(on(s as u64 + 1, open + 2.0 * hit as f32, 1.0, None));
                    }
                    assert!(rms(&run(&mut e, 0.3)) > 0.01);
                }
                for id in 1..=6 {
                    e.handle_event(PlayEvent::NoteOff { event_id: id, release_velocity: 0.5 });
                }
                run(&mut e, 4.0);
                assert!(!e.is_sounding());
                assert!(rms(&run(&mut e, 0.1)) < 1e-6);
            }
        }
    }

    #[test]
    fn six_notes_take_six_strings() {
        let mut e = engine(Model::Humbucker, 48_000.0);
        for (i, pitch) in [40.0, 47.0, 52.0, 56.0, 59.0, 64.0].into_iter().enumerate() {
            e.handle_event(on(i as u64 + 1, pitch, 0.6, None));
        }
        run(&mut e, 0.05);
        assert_eq!(e.players.iter().filter(|p| p.is_busy()).count(), 6);
    }

    #[test]
    fn the_controls_change_the_sound() {
        let play = |change: &[(P, f32)]| {
            let mut e = engine(Model::TripleSingle, 48_000.0);
            for (id, v) in change {
                e.set_param(*id, *v);
            }
            for (s, open) in STANDARD_TUNING.into_iter().enumerate() {
                e.handle_event(on(s as u64 + 1, open, 0.7, Some(s as u8 + 1)));
            }
            run(&mut e, 0.5)
        };
        let plain = play(&[]);
        for (id, v) in [
            (P::Model, 1.0), (P::Model, 2.0), (P::Model, 3.0), (P::Strings, 1.0), (P::Pickup, 0.0), (P::Pickup, 0.25), (P::Pickup, 0.5),
            (P::Pickup, 0.75), (P::Volume, 0.5), (P::Tone, 0.0), (P::PickPosition, 0.3), (P::PickHardness, 0.0), (P::PickNoise, 1.0),
            (P::FingerMix, 1.0), (P::FretBuzz, 1.0), (P::StringDamping, 1.0), (P::Inharmonicity, 1.0), (P::PitchGlide, 1.0),
            (P::BodyResonance, 1.0), (P::MasterGain, 0.4),
        ] {
            let other = play(&[(id, v)]);
            let d: Vec<f32> = plain.iter().zip(&other).map(|(a, b)| a - b).collect();
            assert!(rms(&d) > 0.01 * rms(&plain), "{id:?} {v}");
        }
        // The tone control takes the high partials. Two differences weigh them by the square of the frequency.
        let high = |x: &[f32]| rms(&x.windows(3).map(|w| w[2] - 2.0 * w[1] + w[0]).collect::<Vec<_>>()) / rms(x);
        assert!(high(&play(&[(P::Tone, 0.0)])) < 0.6 * high(&plain));
    }

    /// Legato is hardly louder than the pick, though the old note still sounds, and a palm-muted note starts like an open one but is gone soon.
    #[test]
    fn articulations_keep_their_place() {
        for (model, pickup) in [(Model::TripleSingle, 1.0), (Model::Humbucker, 0.0)] {
            for (string, fret) in [(1u8, 5.0), (3, 5.0), (6, 3.0)] {
                let play = |articulation, up: f32| {
                    let mut e = engine(model, 48_000.0);
                    e.set_param(P::Pickup, pickup);
                    let pitch = STANDARD_TUNING[string as usize - 1] + fret;
                    if up != 0.0 {
                        e.handle_event(on(1, pitch - up, 0.7, Some(string)));
                        run(&mut e, 0.3);
                    }
                    e.handle_event(PlayEvent::NoteOn {
                        event_id: 2, pitch_semitones: pitch, velocity: 0.7, articulation, string: Some(string), fret: None,
                        pick_direction: PickDirection::Down, harmonic_node: 0,
                    });
                    let x = run(&mut e, 0.5);
                    let peak = x.iter().fold(0.0f32, |m, v| m.max(v.abs()));
                    (peak, rms(&x[19_200..]))
                };
                let (open, ringing) = play(Articulation::Normal, 0.0);
                for (a, up) in [(Articulation::Hammer, 2.0), (Articulation::Pull, -2.0), (Articulation::Slide, 2.0)] {
                    let ratio = play(a, up).0 / open;
                    assert!((0.2..1.6).contains(&ratio), "{model:?} string {string} {a:?}: {ratio}");
                }
                let (peak, late) = play(Articulation::PalmMute, 0.0);
                assert!((0.4..1.1).contains(&(peak / open)), "{model:?} string {string} palm: {}", peak / open);
                assert!(late / ringing < 0.25, "{model:?} string {string} palm rings on: {}", late / ringing);
            }
        }
    }

    #[test]
    fn the_switch_turns_without_a_click() {
        let mut e = engine(Model::TripleSingle, 48_000.0);
        e.handle_event(on(1, 40.0, 0.7, None));
        run(&mut e, 0.5);
        let step = |x: &[f32]| x.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        let before = step(&run(&mut e, 0.1));
        e.set_param(P::Pickup, 0.0);
        assert!(step(&run(&mut e, 0.1)) < 3.0 * before);
    }
}
