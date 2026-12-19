// fluoddity-scr: Fluoddity-Web 54ae1f4, src/particleSystem/shaders/cohortRules.wgsl (MIT, Copyright (c) 2026 Jesse Gelders). Changed where marked `fluoddity-scr:` (species, the retired mutation).
// ============================================================================
// cohortRules.wgsl -- bake each config slot's cohort mutation into its rule.
//
// One invocation per slot of the config buffer (see configSlots.ts for what a
// slot is). Each replaces its slot's PARENT rule with the rule that slot's
// particles obey, so entityUpdate.wgsl reads a finished rule instead of deriving
// one per particle per step.
//
// THE SAME derive_entity_rule, FROM THE SAME FILE, that deriveRule.wgsl runs for
// the archive's offline rebuild of an adopted rule. That is what keeps the
// rebuild bit-identical to the rule the particle was running: there is still
// exactly one implementation, it has just moved from "every particle, every
// step" to "every slot, every upload".
//
// IN PLACE, AND THEREFORE NOT IDEMPOTENT. Running this twice over one upload
// would mutate the already-mutated rule. The host only dispatches it after
// `uploadConfigs` has rewritten the parent configs -- see `rulesDirty` in
// particleSystem.ts.
// ============================================================================

#include "common.wgsl"
#include "rule.wgsl"

@group(0) @binding(0) var<storage, read_write> configs : array<ConfigData>;
// fluoddity-scr: each slot's cohort within its species (`slots.rs`
// `world_slots`): the slot index itself for one species, which is upstream's
// studio layout; with several, a species' cohorts count from 0 again, and
// copies of a cohort share its number (and so its rule). fluoddity-scr:
// .y is 1 where the slot mutates the retired way (format-v7 presets,
// `SimulationConfig::mutation_v1`), else 0.
@group(0) @binding(1) var<storage, read> cohort_of : array<vec2f>;

// Studio: slot i is cohort i. Sand: every slot is cohort 0 of its own config.
// Must match the same-named constant entityUpdate.wgsl is built with; both are
// set from one field in particleSystem.ts.
override CONFIG_PER_COHORT: bool = false;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) gid: vec3u) {
    let slot = gid.x;
    if (slot >= arrayLength(&configs)) { return; }
    let cohort = select(0.0, cohort_of[slot].x, CONFIG_PER_COHORT);
    let config = configs[slot];
    // fluoddity-scr: the retired mutation for format-v7 presets.
    if (cohort_of[slot].y > 0.5) {
        configs[slot].rule = derive_entity_rule_v1(config.rule, cohort, config);
    } else {
        configs[slot].rule = derive_entity_rule(config.rule, cohort, config);
    }
}
