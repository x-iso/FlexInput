//! Per-module UI/graph classification — the UI layer of the module-registry
//! seam (Phase C).
//!
//! Centralizes the uniform boolean predicates ABOUT a module (properties, not
//! rendering) that were otherwise scattered as ad-hoc `matches!(module_id, …)`
//! lists across graph-building, pin glow, and gamepad-nav. Each predicate is the
//! kind of fact a future runtime plugin would declare about itself; the actual
//! body/pinned RENDER dispatch stays match-based for now (heterogeneous
//! signatures — see the Phase C notes). Keyed by `module_id` string.
//!
//! When adding a module that shares one of these behaviours, add its id here
//! rather than to each call site.

/// A module that RE-PUBLISHES the AutoMap bus into its OWN `collector:{uid}` key
/// (mirroring the Collector's phase-1 copy). A node downstream of one of these
/// must read from that collector key rather than recursing past it — the graph
/// builder's automap-source resolver stops here. `feedback_control` is NOT in
/// this set (it recurses past to the upstream device).
pub(crate) fn republishes_automap_bus(module_id: &str) -> bool {
    matches!(
        module_id,
        "module.automap_collect"
            | "module.automap_math"
            | "module.audio_stream_haptics"
            | "module.jsm"
            | "module.network_send"
            | "module.network_recv"
            | "module.automap_response_curve"
            | "module.automap_twoway_response_curve"
            | "module.area_mapper"
            | "module.stick_rotation"
            | "processing.rws"
    )
}

/// A module whose output pin glow comes from WALKING ITS AUTOMAP INPUT (it
/// passes the bus straight through / only injects feedback), rather than from
/// its own `last_out`. Without this its passthrough output slot (`last_out[0]`
/// = None) would never light despite live upstream signals.
pub(crate) fn glows_from_automap_input(module_id: &str) -> bool {
    matches!(
        module_id,
        "module.automap_split"
            | "module.automap_math"
            | "module.automap_collect"
            | "module.remapper"
            | "module.audio_stream_haptics"
            | "module.jsm"
            | "module.touch_zones"
            | "module.automap_response_curve"
            | "module.automap_twoway_response_curve"
            | "module.area_mapper"
            | "module.stick_rotation"
    )
}

/// A module whose body carries a gamepad-navigable response curve (the nav
/// driver can open + edit its curve points). Curve-primitive nodes plus modules
/// that embed one (ASTH's EQ, Vec Reshape).
pub(crate) fn has_nav_response_curve(module_id: &str) -> bool {
    matches!(
        module_id,
        "module.response_curve"
            | "module.vec_response_curve"
            | "module.twoway_response_curve"
            | "module.automap_response_curve"
            | "module.automap_twoway_response_curve"
            | "module.audio_stream_haptics"
            | "module.vec_reshape"
            | "generator.envelope"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asth_carries_the_expected_ui_properties() {
        // The pilot module must be in every set it was hardcoded into before the
        // registry, and a plain node must be in none.
        let asth = "module.audio_stream_haptics";
        assert!(republishes_automap_bus(asth));
        assert!(glows_from_automap_input(asth));
        assert!(has_nav_response_curve(asth));
        for f in [republishes_automap_bus, glows_from_automap_input, has_nav_response_curve] {
            assert!(!f("module.label"), "a plain module must not match any UI property");
        }
    }

    // The JSM module publishes the bus it was handed, with the config applied:
    // a downstream node must read its collector key, not walk past it to the pad.
    #[test]
    fn jsm_republishes_the_bus_it_was_given() {
        assert!(republishes_automap_bus("module.jsm"));
        assert!(glows_from_automap_input("module.jsm"));
        assert!(!has_nav_response_curve("module.jsm"));
    }

    #[test]
    fn republish_set_matches_the_engine_injectors() {
        // Mirrors the graph builder's automap-source stop set. feedback_control is
        // deliberately excluded (it recurses past to the upstream device).
        assert!(republishes_automap_bus("module.automap_collect"));
        assert!(republishes_automap_bus("module.network_send"));
        assert!(republishes_automap_bus("module.network_recv"));
        assert!(!republishes_automap_bus("module.feedback_control"));
    }

    // A module that hands on a bus of its own has to be one the Combiner can
    // trace, or that input offers nothing and the Combiner lists no conflicts to
    // resolve — which is what happened to the JSM module, and again to Feedback
    // Control. The Combiner's set is no longer hand-typed: it is derived from
    // the registry (an AutoMap output = bus-shaped), so the guard is that the
    // two views agree, axis of drift closed by construction.
    #[test]
    fn every_bus_shaped_module_is_one_the_combiner_knows() {
        for r in flexinput_modules::all_modules() {
            let d = r.descriptor;
            let bus_shaped = d
                .outputs
                .iter()
                .any(|p| p.signal_type == flexinput_core::SignalType::AutoMap);
            assert_eq!(
                crate::canvas::viewer::bus_label(d.id).is_some(),
                bus_shaped,
                "{}: the Combiner's bus set is the registry's AutoMap-output set",
                d.id
            );
        }
        // The two named lessons, and a plain non-bus module, checked by hand.
        for module in ["module.jsm", "module.feedback_control", "processing.rws"] {
            assert!(crate::canvas::viewer::bus_label(module).is_some(), "{module} must be known");
        }
        assert!(crate::canvas::viewer::bus_label("module.curve").is_none(),
            "a module that isn't bus-shaped has no business in that list");
    }
}
