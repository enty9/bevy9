// Authoritative moving beacon demonstrating `net` Rhai API & `on_rpc` hook.
let elapsed = 0.0;
let pulse_count = 0;
let initialized_online = false;

fn on_start() {
    elapsed = 0.0;
    pulse_count = 0;
    initialized_online = false;
}

fn on_fixed_update(dt) {
    if !net.is_server() {
        return;
    }
    if !initialized_online {
        initialized_online = true;
        net.set_state("status", "online");
        net.set_state("pulses", 0);
    }
    elapsed += dt;
    let x = sin(elapsed * 1.5) * 3.5;
    transform.set_translation(vec3(x, 1.2, -2.5));
    let next_pulse = (elapsed / 2.0).to_int();
    if next_pulse > pulse_count {
        pulse_count = next_pulse;
        net.set_state("pulses", pulse_count);
        net.send_entity_rpc("announce", "all", [pulse_count]);
    }
}

fn on_rpc(name, sender, payload) {
    if name == "ping" && net.is_server() {
        net.set_state("last_ping_sender", sender);
        net.send_entity_rpc("pong", "all", payload);
    }
}
