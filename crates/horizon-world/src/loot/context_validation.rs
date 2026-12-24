//! Context checks for explicit tables used by the loot command.

use super::{LootData, loot_id};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

impl LootData {
    /// `ValidationWrapper.validateAndGet`: validate against CHEST or FISHING.
    /// Both allow ORIGIN and THIS_ENTITY. FISHING also provides TOOL.
    pub fn valid_command_loot_context(&self, table: &Value, fishing: bool) -> bool {
        let result = Validation {
            data: self,
            fishing,
            visiting: HashSet::new(),
            completed: HashMap::new(),
        }
        .table(table);
        if let Err(problem) = result {
            log::warn!("Failed to validate loot table for the command: {problem}");
        }
        result.is_ok()
    }
}

type Check<T = ()> = Result<T, &'static str>;

/// The longest chain of references followed. The walk recurses, so an endless chain of
/// different resources would overflow the server thread's stack.
const MAX_REFERENCE_DEPTH: usize = 512;

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
enum Registry {
    Table,
    Modifier,
    Predicate,
}

struct Validation<'a> {
    data: &'a LootData,
    fishing: bool,
    visiting: HashSet<(Registry, String)>,
    completed: HashMap<(Registry, String), Option<bool>>,
}

impl Validation<'_> {
    fn reference(&mut self, registry: Registry, id: &str) -> Check<Option<bool>> {
        let id = (registry, loot_id(id));
        if let Some(&known) = self.completed.get(&id) {
            return Ok(known);
        }
        let value = match registry {
            Registry::Table => self.data.tables.get(&id.1),
            Registry::Modifier => self.data.modifiers.get(&id.1),
            Registry::Predicate => self.data.predicates.get(&id.1),
        }
        .ok_or("a referenced loot resource is missing")?;
        if self.visiting.len() >= MAX_REFERENCE_DEPTH {
            return Err("loot resources refer to each other too deeply");
        }
        if !self.visiting.insert(id.clone()) {
            return Err("a loot resource refers to itself");
        }
        let result = match registry {
            Registry::Table => self.table(value).map(|()| None),
            Registry::Modifier => self.modifier(value).map(|()| None),
            Registry::Predicate => self.condition(value),
        };
        self.visiting.remove(&id);
        if let Ok(known) = result {
            self.completed.insert(id, known);
        }
        result
    }

    fn table(&mut self, value: &Value) -> Check {
        if let Some(id) = value.as_str() {
            if let Some(tag) = id.strip_prefix('#') {
                for member in self.data.tag("loot_table", &loot_id(tag)) {
                    self.reference(Registry::Table, &member).map(drop)?;
                }
                return Ok(());
            }
            return self.reference(Registry::Table, id).map(drop);
        }
        if let Some(values) = value.as_array() {
            return values.iter().try_for_each(|table| self.table(table));
        }
        for pool in values(&value["pools"]) {
            if self.condition(&pool["condition"])? != Some(false) {
                self.modifier(&pool["modifier"])?;
                self.provider(&pool["rolls"])?;
                self.provider(&pool["bonus_rolls"])?;
                for entry in values(&pool["entries"]) {
                    self.entry(entry)?;
                }
            }
        }
        self.modifier(&value["modifier"])
    }

    fn entry(&mut self, value: &Value) -> Check {
        let entry_kind = kind(value);
        let can_pass = self.condition(&value["condition"])? != Some(false);
        // UniformContainerBase validates its modifier even when its entry cannot expand.
        if can_pass
            || matches!(
                entry_kind,
                "item" | "empty" | "dynamic" | "loot_table" | "tag" | "slots"
            )
        {
            self.modifier(&value["modifier"])?;
        }
        match entry_kind {
            "loot_table" => self.table(&value["value"])?,
            "alternatives" | "group" | "sequence" => {
                for child in values(&value["children"]) {
                    self.entry(child)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn modifier(&mut self, value: &Value) -> Check {
        if let Some(id) = value.as_str() {
            return self.reference(Registry::Modifier, id).map(drop);
        }
        if let Some(values) = value.as_array() {
            return values
                .iter()
                .try_for_each(|modifier| self.modifier(modifier));
        }
        if self.condition(&value["condition"])? == Some(false) {
            return Ok(());
        }
        match kind(value) {
            "enchanted_count_increase" => Err("attacking_entity is unavailable"),
            "copy_state" => Err("block_state is unavailable"),
            "apply_bonus" if !self.fishing => Err("tool is unavailable"),
            "copy_name" | "copy_components" if !self.has_target(&value["source"]) => {
                Err("the modifier's source is unavailable")
            }
            "fill_player_head" | "set_name" | "set_lore" if !self.has_target(&value["entity"]) => {
                Err("the modifier's entity is unavailable")
            }
            "copy_custom_data" => {
                let source = &value["source"];
                let target = if kind(source) == "context" {
                    &source["target"]
                } else {
                    source
                };
                self.has_target(target)
                    .then_some(())
                    .ok_or("the source of custom data is unavailable")
            }
            "enchant_randomly" | "enchant_with_levels"
                if value["include_additional_cost_component"].as_bool() == Some(true) =>
            {
                Err("additional_cost_component_allowed is unavailable")
            }
            "enchant_with_levels" => self.provider(&value["levels"]),
            "set_enchantments" => match value["enchantments"].as_object() {
                Some(enchantments) => enchantments
                    .values()
                    .try_for_each(|level| self.provider(level)),
                None => Ok(()),
            },
            "set_custom_model_data" => {
                self.provider(&value["floats"]["values"])?;
                self.provider(&value["colors"]["values"])
            }
            "set_count" => self.provider(&value["count"]),
            "set_damage" => self.provider(&value["damage"]),
            "set_ominous_bottle_amplifier" => self.provider(&value["amplifier"]),
            "set_random_dyes" => self.provider(&value["number_of_dyes"]),
            "limit_count" => self.range(&value["limit"]),
            "set_attributes" => values(&value["modifiers"])
                .iter()
                .try_for_each(|modifier| self.provider(&modifier["amount"])),
            "set_stew_effect" => values(&value["effects"])
                .iter()
                .try_for_each(|effect| self.provider(&effect["duration"])),
            "modify_contents" => self.modifier(&value["modifier"]),
            "sequence" => self.modifier_set(&value["functions"]),
            "filtered" => {
                self.modifier(&value["on_pass"])?;
                self.modifier(&value["on_fail"])
            }
            "set_contents" => values(&value["entries"])
                .iter()
                .try_for_each(|entry| self.entry(entry)),
            _ => Ok(()),
        }
    }

    fn modifier_set(&mut self, functions: &Value) -> Check {
        if let Some(tag) = functions.as_str().and_then(|id| id.strip_prefix('#')) {
            return self
                .tag_members("item_modifier", tag)?
                .iter()
                .try_for_each(|member| self.reference(Registry::Modifier, member).map(drop));
        }
        self.modifier(functions)
    }

    /// Only statically known conditions can hide unavailable parameters.
    /// `LootItemCondition.canPass` treats an unknown result as reachable.
    fn condition(&mut self, value: &Value) -> Check<Option<bool>> {
        if let Some(id) = value.as_str() {
            return self.reference(Registry::Predicate, id);
        }
        if let Some(terms) = value.as_array() {
            return combine(terms.iter().map(|term| self.condition(term)), false);
        }
        match kind(value) {
            "all_of" | "any_of" => self.condition_set(&value["terms"], kind(value) == "any_of"),
            "inverted" => Ok(self.condition(&value["term"])?.map(|matches| !matches)),
            "match_tool" if !self.fishing => Ok(Some(false)),
            "survives_explosion" => Ok(Some(true)),
            "damage_source_properties"
            | "killed_by_player"
            | "match_block"
            | "enchantment_active_check" => Ok(Some(false)),
            "entity_properties" | "entity_scores" if !self.has_target(&value["entity"]) => {
                Ok(Some(false))
            }
            "int_value_check" | "float_value_check" => {
                self.provider(&value["value"])?;
                self.range(&value["test"])?;
                Ok(None)
            }
            "time_check" => {
                self.range(&value["value"])?;
                Ok(None)
            }
            _ => Ok(None),
        }
    }

    fn condition_set(&mut self, terms: &Value, any: bool) -> Check<Option<bool>> {
        if let Some(tag) = terms.as_str().and_then(|id| id.strip_prefix('#')) {
            let members = self.tag_members("predicate", tag)?;
            return combine(
                members
                    .iter()
                    .map(|member| self.reference(Registry::Predicate, member)),
                any,
            );
        }
        let terms = match terms {
            Value::Array(terms) => terms.as_slice(),
            Value::Null => &[],
            term => std::slice::from_ref(term),
        };
        combine(terms.iter().map(|term| self.condition(term)), any)
    }

    fn tag_members(&self, registry: &str, tag: &str) -> Check<Vec<String>> {
        let name = loot_id(tag);
        if self
            .data
            .tags
            .get(registry)
            .is_none_or(|tags| !tags.contains_key(&name))
        {
            return Err("a referenced loot tag is missing");
        }
        Ok(self.data.tag(registry, &name))
    }

    fn provider(&mut self, value: &Value) -> Check {
        let fields: &[&str] = match kind(value) {
            "enchantment_level" => return Err("enchantment_level is unavailable"),
            "score" => {
                if kind(&value["target"]) == "context"
                    && !self.has_target(&value["target"]["target"])
                {
                    return Err("the scoreboard target is unavailable");
                }
                &["fallback"]
            }
            "storage" => &["fallback"],
            "uniform" => &["min", "max"],
            "binomial" => &["n", "p"],
            "add" | "sub" | "mul" | "div" | "mod" | "floor_div" | "floor_mod" => &["left", "right"],
            "pow" => &["base", "exponent"],
            "avg" | "min" | "max" => &["inputs"],
            "abs" | "negate" | "ceil" | "floor" | "round" | "sin" | "cos" | "sqrt" | "from_int"
            | "from_float" => &["input"],
            "conditional" => {
                let condition = self.condition(&value["condition"])?;
                if condition != Some(false) {
                    self.provider(&value["on_true"])?;
                }
                if condition != Some(true) {
                    self.provider(&value["on_false"])?;
                }
                return Ok(());
            }
            _ => &[],
        };
        if let Some(values) = value.as_array() {
            return values.iter().try_for_each(|value| self.provider(value));
        }
        for field in fields {
            self.provider(&value[field])?;
        }
        Ok(())
    }

    fn range(&mut self, value: &Value) -> Check {
        self.provider(&value["min"])?;
        self.provider(&value["max"])
    }

    fn has_target(&self, value: &Value) -> bool {
        match value.as_str() {
            Some("tool") => self.fishing,
            None | Some("this") => true,
            Some(_) => false,
        }
    }
}

fn combine(terms: impl IntoIterator<Item = Check<Option<bool>>>, any: bool) -> Check<Option<bool>> {
    let mut state = Some(!any);
    for term in terms {
        match term? {
            Some(value) if value == any => state = Some(any),
            None if state != Some(any) => state = None,
            _ => {}
        }
    }
    Ok(state)
}

fn kind(value: &Value) -> &str {
    match value["type"].as_str().unwrap_or("").split_once(':') {
        Some(("" | "minecraft", name)) => name,
        Some(_) => "",
        None => value["type"].as_str().unwrap_or(""),
    }
}

fn values(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    #[test]
    fn command_validates_each_member_of_a_nested_loot_table_tag() {
        let root = std::env::temp_dir().join(format!("loot-command-tags-{}", std::process::id()));
        let data = root.join("data/minecraft");
        for (path, contents) in [
            ("loot_table/empty.json", r#"{"pools":[]}"#),
            (
                "loot_table/with_tool.json",
                r#"{"pools":[],"modifier":{"type":"minecraft:apply_bonus","enchantment":"minecraft:fortune","formula":"minecraft:ore_drops"}}"#,
            ),
            (
                "tags/loot_table/empty_only.json",
                r#"{"values":["minecraft:empty"]}"#,
            ),
            (
                "tags/loot_table/mixed.json",
                r#"{"values":["minecraft:empty","minecraft:with_tool"]}"#,
            ),
        ] {
            let file = data.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, contents).unwrap();
        }
        fs::write(root.join("items.json"), "{}").unwrap();
        let defaults = crate::item_defaults::read(&root).unwrap();
        let loot = LootData::load(&root, &crate::loot::PackOverlay::NONE, &defaults).unwrap();
        fs::remove_dir_all(&root).unwrap();

        let nested = |value| json!({"pools": [{"rolls": 1, "entries": [{"type": "minecraft:loot_table", "value": value}]}]});
        assert!(loot.valid_command_loot_context(&nested("#minecraft:empty_only"), false));
        assert!(!loot.valid_command_loot_context(&nested("#minecraft:mixed"), false));
        assert!(loot.valid_command_loot_context(&nested("#minecraft:mixed"), true));
    }

    #[test]
    fn command_refuses_a_chain_of_tables_too_long_to_follow() {
        let root = std::env::temp_dir().join(format!("loot-command-chain-{}", std::process::id()));
        let tables = root.join("data/minecraft/loot_table");
        fs::create_dir_all(&tables).unwrap();
        for i in 0..2000 {
            let next = format!("minecraft:{}", i + 1);
            let entry = json!({"type": "minecraft:loot_table", "value": next});
            let table = json!({"pools": [{"rolls": 1, "entries": [entry]}]});
            fs::write(tables.join(format!("{i}.json")), table.to_string()).unwrap();
        }
        fs::write(tables.join("2000.json"), r#"{"pools":[]}"#).unwrap();
        fs::write(root.join("items.json"), "{}").unwrap();
        let defaults = crate::item_defaults::read(&root).unwrap();
        let loot = LootData::load(&root, &crate::loot::PackOverlay::NONE, &defaults).unwrap();
        fs::remove_dir_all(&root).unwrap();

        let from = |first: u32| json!(format!("minecraft:{first}"));
        assert!(loot.valid_command_loot_context(&from(1600), false));
        assert!(!loot.valid_command_loot_context(&from(0), false));
    }
}
