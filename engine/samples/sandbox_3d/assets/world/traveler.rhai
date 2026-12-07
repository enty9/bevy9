// Hold D to travel east past 1,000 units while FloatingOrigin keeps local coordinates bounded.
// Hold A to travel back toward the starting sphere at world X = 2.
fn on_fixed_update(dt) {
    let axis = input.axis_3d("move");
    if axis.x != 0.0 {
        let pos = transform.translation;
        let speed = 240.0;
        transform.set_translation(vec3(pos.x + axis.x * speed * dt, pos.y, pos.z));
    }
}
