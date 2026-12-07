// Cross the x=0 cell boundary with A/D while the game camera stays put.
fn on_fixed_update(dt) {
    let axis = input.axis_3d("move");
    if axis.x != 0.0 {
        let pos = transform.translation;
        let x = pos.x + axis.x * 4.0 * dt;
        if x >= -4.0 && x <= 4.0 {
            transform.set_translation(vec3(x, pos.y, pos.z));
        }
    }
}
