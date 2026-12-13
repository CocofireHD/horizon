//! The two component layouts changed in 1.21.6, from ItemAttributeModifiers.Entry.STREAM_CODEC
//! and Equippable.STREAM_CODEC. Raw values stored in a Stack always use the pinned layout.
use super::*;
use crate::Error;

pub(super) fn read(kind: i32, r: &mut Reader) -> Result<Option<Vec<u8>>> {
    if matches!(kind, component::CONSUMABLE | component::DEATH_PROTECTION)
        && matches!(ids::active(), Some((_, ids::Way::Up)))
    {
        // Stored raw values are in the pinned numbering, so an older sender's
        // sound and mob-effect ids are renumbered into it here.
        return consume_rewrite(kind, r, true).map(Some);
    }
    if ids::quirks().components_before_1_21_6 {
        rewrite(kind, r, true)
    } else {
        Ok(None)
    }
}

pub(super) fn write(kind: i32, bytes: &[u8]) -> Option<Vec<u8>> {
    if kind == component::BLOCKS_ATTACKS
        && matches!(ids::active(), Some((ids, ids::Way::Down)) if ids.quirks.blocks_attacks_bypass_is_tag)
    {
        return super::skip::blocks_attacks_bypass(bytes, false).ok();
    }
    if matches!(ids::active(), Some((_, ids::Way::Down)))
        && matches!(kind, component::CONSUMABLE | component::DEATH_PROTECTION)
    {
        return consume_rewrite(kind, &mut Reader::new(bytes), false).ok();
    }
    if matches!(ids::active(), Some((ids, ids::Way::Down)) if ids.quirks.components_before_1_21_6) {
        rewrite(kind, &mut Reader::new(bytes), false).ok().flatten()
    } else {
        None
    }
}

/// A consumable or death-protection value renumbered for the other side:
/// mob effects it lacks drop out of apply/remove lists; other effect
/// kinds pass through with their fields restated, and sounds are
/// renumbered (a sound written down that the client lacks stands in as
/// its first sound event instead of losing the whole component).
fn consume_rewrite(kind: i32, r: &mut Reader, up: bool) -> Result<Vec<u8>> {
    let mut w = Writer::new();
    if kind == component::CONSUMABLE {
        w.f32(r.f32()?);
        w.varint(r.varint()?);
        sound(r, &mut w, true)?;
        w.bool(r.bool()?);
    }
    let n = r.count(r.remaining())?;
    let mut effects: Vec<Vec<u8>> = r.vec_for(n)?;
    for _ in 0..n {
        Reader::grow_charged(&mut effects, n);
        let effect = consume_effect_rewrite(r, up)?;
        r.charge(effect.len())?;
        effects.push(effect);
    }
    w.varint(effects.len() as i32);
    for effect in effects {
        w.bytes(&effect);
    }
    Ok(w.data)
}

fn remap_effect(id: i32, up: bool) -> Option<i32> {
    let (ids, _) = ids::active()?;
    if up {
        ids.mob_effect.up(id)
    } else {
        ids.mob_effect.down(id)
    }
}

fn consume_effect_rewrite(r: &mut Reader, up: bool) -> Result<Vec<u8>> {
    let mut w = Writer::new();
    match r.varint()? {
        // apply_effects: effects, probability.
        0 => {
            w.varint(0);
            let n = r.count(r.remaining())?;
            let mut entries: Vec<Vec<u8>> = r.vec_for(n)?;
            for _ in 0..n {
                Reader::grow_charged(&mut entries, n);
                let effect = r.varint()?;
                let start = r.position();
                effect_details_down(r)?;
                if let Some(mapped) = remap_effect(effect, up) {
                    let mut entry = Writer::new();
                    entry.varint(mapped);
                    entry.bytes(r.since(start));
                    r.charge(entry.data.len())?;
                    entries.push(entry.data);
                }
            }
            w.varint(entries.len() as i32);
            for entry in entries {
                w.bytes(&entry);
            }
            w.f32(r.f32()?);
        }
        // remove_effects: a mob effect holder set.
        1 => {
            w.varint(1);
            match r.varint()? {
                0 => {
                    w.varint(0);
                    w.string(&r.string(32767)?);
                }
                first => {
                    let n = usize::try_from(first)
                        .map_err(|_| Error::new("negative holder set size"))?
                        - 1;
                    if n > r.remaining() {
                        return Err(Error::new("holder set past the end"));
                    }
                    let types: Vec<i32> = (0..n)
                        .map(|_| r.varint().map(|id| remap_effect(id, up)))
                        .collect::<Result<Vec<_>>>()?
                        .into_iter()
                        .flatten()
                        .collect();
                    w.varint(types.len() as i32 + 1);
                    for ty in types {
                        w.varint(ty);
                    }
                }
            }
        }
        // clear_all_effects.
        2 => {
            w.varint(2);
        }
        // teleport_randomly: diameter, directionalParticles.
        3 => {
            w.varint(3);
            w.f32(r.f32()?);
            w.bool(r.bool()?);
        }
        // play_sound.
        4 => {
            w.varint(4);
            sound(r, &mut w, true)?;
        }
        other => return Err(Error::new(format!("unknown consume effect type {other}"))),
    }
    Ok(w.data)
}

fn effect_details_down(r: &mut Reader) -> Result<()> {
    let _nested = Nested::enter()?;
    r.varint()?;
    r.varint()?;
    r.bool()?;
    r.bool()?;
    r.bool()?;
    if r.bool()? {
        effect_details_down(r)?;
    }
    Ok(())
}

fn rewrite(kind: i32, r: &mut Reader, up: bool) -> Result<Option<Vec<u8>>> {
    let mut w = Writer::new();
    match kind {
        component::ATTRIBUTE_MODIFIERS => {
            let n = r.count(65536)?;
            w.varint(n as i32);
            for _ in 0..n {
                let attribute = r.varint()?;
                let mapped = match ids::active() {
                    Some((ids, ids::Way::Up)) => ids.attribute.up(attribute),
                    Some((ids, ids::Way::Down)) => ids.attribute.down(attribute),
                    None => Some(attribute),
                }
                .ok_or_else(|| Error::new("attribute absent from target registry"))?;
                w.varint(mapped);
                w.string(&r.string(32767)?);
                w.f64(r.f64()?);
                w.varint(r.varint()?);
                w.varint(r.varint()?);
                if up {
                    w.varint(0); // Display.Default, added in 1.21.6.
                } else {
                    match r.varint()? {
                        0 | 1 => {}
                        2 => {
                            r.nbt()?;
                        }
                        _ => return Err(Error::new("unknown attribute modifier display")),
                    }
                }
            }
        }
        component::EQUIPPABLE => {
            w.varint(r.varint()?);
            sound(r, &mut w, false)?;
            for _ in 0..2 {
                let present = r.bool()?;
                w.bool(present);
                if present {
                    w.string(&r.string(32767)?);
                }
            }
            let allowed = r.bool()?;
            w.bool(allowed);
            if allowed {
                let n = r.varint()?;
                if n == 0 {
                    w.varint(0);
                    w.string(&r.string(32767)?);
                } else {
                    let count = usize::try_from(n.wrapping_sub(1))
                        .map_err(|_| Error::new("negative holder set size"))?;
                    if count > r.remaining() {
                        return Err(Error::new("holder set past the end"));
                    }
                    let mut entities = Vec::with_capacity(r.initial_capacity(count));
                    for _ in 0..count {
                        Reader::grow_charged(&mut entities, count);
                        entities.push(ids::entity_type(r.varint()?));
                    }
                    let entities: Vec<_> = entities.into_iter().filter(|id| *id >= 0).collect();
                    w.varint(entities.len() as i32 + 1);
                    for entity in entities {
                        w.varint(entity);
                    }
                }
            }
            let before_5 =
                ids::active().is_some_and(|(ids, _)| ids.quirks.components_before_1_21_5);
            for _ in 0..3 {
                w.bool(r.bool()?);
            }
            if up && before_5 {
                w.bool(false);
            } else {
                let interact = r.bool()?;
                if !before_5 {
                    w.bool(interact);
                }
            }
            if up {
                w.bool(false); // Equippable's default canBeSheared.
                w.varint(1448); // Pinned item.shears.snip (1447) as a sound holder.
            } else {
                r.bool()?;
                skip_sound(r)?;
            }
        }
        _ => return Ok(None),
    }
    Ok(Some(w.data))
}

/// A sound holder that isn't written on: read past, whatever the other side has.
fn skip_sound(r: &mut Reader) -> Result<()> {
    if r.varint()? == 0 {
        r.string(32767)?;
        if r.bool()? {
            r.f32()?;
        }
    }
    Ok(())
}

fn sound(r: &mut Reader, w: &mut Writer, stand_in: bool) -> Result<()> {
    let holder = r.varint()?;
    if holder == 0 {
        w.varint(0);
        w.string(&r.string(32767)?);
        let fixed = r.bool()?;
        w.bool(fixed);
        if fixed {
            w.f32(r.f32()?);
        }
    } else {
        // 0 would say a direct sound follows: an event the other side lacks is refused
        // instead, except where `stand_in` (a consumable's sounds): there the other
        // side's first sound event stands in, so the rest of the component (its
        // filtered effects) is not lost with the sound.
        let mapped = match ids::active() {
            None => holder.checked_sub(1),
            Some((ids, ids::Way::Down)) => holder.checked_sub(1).and_then(|id| {
                ids::down_or_substitute(ids.sound_event, ids.substitutes.sound_event, id)
            }),
            Some((ids, ids::Way::Up)) => {
                holder.checked_sub(1).and_then(|id| ids.sound_event.up(id))
            }
        };
        match mapped {
            Some(id) => w.varint(id + 1),
            None if stand_in && matches!(ids::active(), Some((_, ids::Way::Down))) => {
                w.varint(1);
            }
            None => {
                return Err(Error::new(
                    "equip sound absent from the other side's registry",
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::{ServerVersion, ids::Way};

    #[test]
    fn an_equip_sound_the_other_side_lacks_is_refused_not_written_as_direct() {
        let _down = ids::renumbering(ServerVersion::V1_21_5.ids().unwrap(), Way::Down);
        let missing = (0..4000)
            .find(|&id| {
                let (ids, _) = ids::active().unwrap();
                ids::down_or_substitute(ids.sound_event, ids.substitutes.sound_event, id).is_none()
            })
            .unwrap();
        let mut w = Writer::new();
        w.varint(missing + 1);
        let mut out = Writer::new();
        assert!(sound(&mut Reader::new(&w.data), &mut out, false).is_err());
        // A sound it has is written in its id.
        let known = (0..4000).find(|&id| ids::sound_event(id) >= 0).unwrap();
        let mut w = Writer::new();
        w.varint(known + 1);
        let mut out = Writer::new();
        sound(&mut Reader::new(&w.data), &mut out, false).unwrap();
        assert_eq!(
            Reader::new(&out.data).varint().unwrap(),
            ids::sound_event(known) + 1
        );
    }

    fn effect_details(w: &mut Writer) {
        w.varint(0);
        w.varint(100);
        w.bool(false);
        w.bool(false);
        w.bool(false);
        w.bool(false);
    }

    /// Pinned sound event 74 (holder 75) has no 1.21.8 counterpart and no
    /// stand-in: a consumable using it keeps its effect filtering when
    /// written down, the sound going as 1.21.8's first sound event.
    #[test]
    fn a_consumable_sound_the_older_client_lacks_stands_in_so_its_effects_still_filter() {
        let old = ServerVersion::V1_21_8.ids().unwrap();
        let mut consumable = Writer::new();
        consumable.f32(1.0);
        consumable.varint(0);
        consumable.varint(75);
        consumable.bool(true);
        consumable.varint(2);
        consumable.varint(0);
        consumable.varint(2);
        consumable.varint(5);
        effect_details(&mut consumable);
        consumable.varint(39);
        effect_details(&mut consumable);
        consumable.f32(0.5);
        consumable.varint(1);
        consumable.varint(3);
        consumable.varint(39);
        consumable.varint(5);
        let mut w = Writer::new();
        {
            let _down = ids::renumbering(old, Way::Down);
            Component::Raw(consumable.data).write(component::CONSUMABLE, &mut w);
        }
        let mut expected = Writer::new();
        expected.f32(1.0);
        expected.varint(0);
        expected.varint(1);
        expected.bool(true);
        expected.varint(2);
        expected.varint(0);
        expected.varint(1);
        expected.varint(5);
        effect_details(&mut expected);
        expected.f32(0.5);
        expected.varint(1);
        expected.varint(2);
        expected.varint(5);
        assert_eq!(w.data, expected.data);
    }

    /// The same, through death protection's play_sound, after an apply
    /// entry whose only effect the older client lacks.
    #[test]
    fn a_death_protection_sound_the_older_client_lacks_stands_in_after_filtering() {
        let old = ServerVersion::V1_21_8.ids().unwrap();
        let mut death = Writer::new();
        death.varint(2);
        death.varint(0);
        death.varint(1);
        death.varint(39);
        effect_details(&mut death);
        death.f32(0.5);
        death.varint(4);
        death.varint(75);
        let mut w = Writer::new();
        {
            let _down = ids::renumbering(old, Way::Down);
            Component::Raw(death.data).write(component::DEATH_PROTECTION, &mut w);
        }
        let mut expected = Writer::new();
        expected.varint(2);
        expected.varint(0);
        expected.varint(0);
        expected.f32(0.5);
        expected.varint(4);
        expected.varint(1);
        assert_eq!(w.data, expected.data);
    }

    /// A 1.21.8 consumable's sound holder (76: event 75, pinned 76) is
    /// renumbered into the pinned numbering on read (holder 77) and back
    /// down to 76, not shifted twice.
    #[test]
    fn an_older_consumable_sound_round_trips_through_the_pinned_numbering() {
        let old = ServerVersion::V1_21_8.ids().unwrap();
        let mut sender = Writer::new();
        sender.f32(1.0);
        sender.varint(0);
        sender.varint(76);
        sender.bool(true);
        sender.varint(0);
        let pinned = {
            let _up = ids::renumbering(old, Way::Up);
            match Component::read(component::CONSUMABLE, &mut Reader::new(&sender.data)).unwrap() {
                Component::Raw(bytes) => bytes,
                _ => panic!("a consumable reads raw"),
            }
        };
        let mut want = Writer::new();
        want.f32(1.0);
        want.varint(0);
        want.varint(77);
        want.bool(true);
        want.varint(0);
        assert_eq!(pinned, want.data);
        let mut w = Writer::new();
        {
            let _down = ids::renumbering(old, Way::Down);
            Component::Raw(pinned).write(component::CONSUMABLE, &mut w);
        }
        assert_eq!(w.data, sender.data);
    }

    fn bytes(hex: &str) -> Vec<u8> {
        (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn a_shield_bypass_is_a_bare_tag_for_1_21_8_and_a_holder_set_in_the_pinned_layout() {
        // BlocksAttacks of a shield: 0.25 s, cooldown scale 1.0, no damage reductions, item damage
        // 1.0 / 0.0 / 1.0, bypassedBy #minecraft:bypasses_shield (a named HolderSet: 0, then the tag),
        // no block or disable sound.
        let pinned = bytes(concat!(
            "3e800000",
            "3f800000",
            "00",
            "3f800000",
            "00000000",
            "3f800000",
            "01",
            "00",
            "19",
            "6d696e6563726166743a62797061737365735f736869656c64",
            "00",
            "00",
        ));
        let older = bytes(concat!(
            "3e800000",
            "3f800000",
            "00",
            "3f800000",
            "00000000",
            "3f800000",
            "01",
            "19",
            "6d696e6563726166743a62797061737365735f736869656c64",
            "00",
            "00",
        ));
        assert_eq!(skip::blocks_attacks_bypass(&pinned, false).unwrap(), older);
        assert_eq!(skip::blocks_attacks_bypass(&older, true).unwrap(), pinned);
    }

    #[test]
    fn vanilla_1_21_5_component_stacks_match_the_pinned_oracle_and_go_back() {
        // Independent ItemStack.OPTIONAL_STREAM_CODEC output from vanilla 1.21.5 and 26.3.
        // Covers multiple modifiers, bare/list/direct-sound equippables and a following damage value.
        for (label, old, pinned) in [
            (
                "attributes",
                "01f80601000d02020b6d696e6563726166743a783ff80000000000000001150b6d696e6563726166743a793fd00000000000000200",
                "01a40801001002030b6d696e6563726166743a783ff80000000000000001001a0b6d696e6563726166743a793fd0000000000000020000",
            ),
            (
                "equip_bare",
                "01f80601001c034700000001010100",
                "01a40801002003470000000101010000a80b",
            ),
            (
                "equip_list",
                "01f80601001c0448010e6d696e6563726166743a676f6c64011a6d696e6563726166743a6d6973632f70756d706b696e626c757201035e900100000001",
                "01a4080100200448010e6d696e6563726166743a676f6c64011a6d696e6563726166743a6d6973632f70756d706b696e626c75720103659a010000000100a80b",
            ),
            (
                "equip_direct",
                "01f80601001c04000e6d696e6563726166743a74657374014080000000000001010100",
                "01a40801002004000e6d696e6563726166743a7465737401408000000000000101010000a80b",
            ),
            (
                "combined",
                "01f80603000d01000b6d696e6563726166743a7a4008000000000000000003111c034700000001010100",
                "01a40803001001010b6d696e6563726166743a7a400800000000000000000003112003470000000101010000a80b",
            ),
            (
                "profile",
                "01f80601003d010b486f72697a6f6e576972650000",
                "01a40801004800010b486f72697a6f6e57697265000000000000",
            ),
            (
                "container",
                "01f80601004206030100000000000002fa020000",
                "01a40801004d0601010300000000000001d903020000",
            ),
        ] {
            let old = bytes(old);
            let pinned = bytes(pinned);
            let mut r = Reader::new(&old);
            let stack = {
                let _up = ids::renumbering(ServerVersion::V1_21_5.ids().unwrap(), Way::Up);
                Slot::read(&mut r).unwrap()
            };
            assert_eq!(r.remaining(), 0, "{label}");
            let mut expected = Slot::read(&mut Reader::new(&pinned)).unwrap();
            let mut actual = stack.clone();
            actual
                .as_mut()
                .unwrap()
                .added
                .sort_by_key(|(kind, _)| *kind);
            expected
                .as_mut()
                .unwrap()
                .added
                .sort_by_key(|(kind, _)| *kind);
            assert_eq!(actual, expected, "{label}");
            let mut w = Writer::new();
            {
                let _down = ids::renumbering(ServerVersion::V1_21_5.ids().unwrap(), Way::Down);
                Slot::write(&stack, &mut w);
            }
            assert_eq!(w.data, old, "{label}");
            // The cached delimited patch must also contain normalized values.
            let mut w = Writer::new();
            DelimitedSlot::write(&stack, &mut w);
            let read_back = DelimitedSlot::read(&mut Reader::new(&w.data)).unwrap();
            assert_eq!(read_back, stack, "{label}");
        }
    }
}
