//! How the model of an elytra glider follows its motion, from the real client's render states
//! (`traces/1.21.11-model-pose/own_glide.json`). Velocities are in blocks a tick.

/// What the walk swing of the arms and legs is divided by: nothing at a walking pace, very
/// much in fast flight.
pub fn limb_damp(velocity: [f32; 3]) -> f32 {
    let speed_sq: f32 = velocity.iter().map(|v| v * v).sum();
    (speed_sq / 0.2).powi(3).max(1.0)
}

/// The roll (radians) of the body about its own axis while the flight and the look (`yaw` in
/// degrees) part ways horizontally.
pub fn roll(yaw: f32, velocity: [f32; 3]) -> f32 {
    let (sin, cos) = yaw.to_radians().sin_cos();
    let look = [-sin, cos];
    let flight = [velocity[0], velocity[2]];
    let length = flight[0].hypot(flight[1]);
    if length <= 1e-4 {
        return 0.0;
    }
    let dot = (look[0] * flight[0] + look[1] * flight[1]) / length;
    let side = look[1] * flight[0] - look[0] * flight[1];
    dot.clamp(-1.0, 1.0).acos().copysign(side)
}
