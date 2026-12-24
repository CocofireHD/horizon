use crate::game::Game;
use horizon_client::chunk::{BLOCK_BIOME_STRATEGY, Section};
use horizon_client::command::Context;
use horizon_core::bounding_box::BoundingBox;
use horizon_core::paletted::PalettedContainer;
use horizon_gameplay::commands::{fillbiome::FillbiomeHost, host::R};
use std::collections::BTreeMap;

impl FillbiomeHost for Game<'_> {
    fn block_pos_arg(&self, ctx: &Context, name: &str) -> R<[i32; 3]> {
        Game::block_pos_arg(self, ctx, name)
    }
    fn max_block_modifications(&mut self) -> i32 {
        let vanilla_limit = self
            .ui
            .rules
            .int_at(horizon_client::gamerules::vanilla::MAX_BLOCK_MODIFICATIONS);
        let mut limit_override = None;
        self.native_command_block_modification_limit(vanilla_limit, &mut limit_override);
        limit_override.unwrap_or(vanilla_limit).max(1)
    }
    fn biome_index(&self, name: &str) -> Option<usize> {
        world_biomes!(self).list.iter().position(|b| b.name == name)
    }
    fn column_loaded(&self, key: (i32, i32)) -> bool {
        self.world.chunks.contains_key(&key)
    }
    /// `FillBiomeCommand.makeResolver`: preserve the biome outside the box or filter.
    fn fill_biomes(
        &mut self,
        columns: &[(i32, i32)],
        region: BoundingBox,
        filter: Option<&str>,
        target: u16,
    ) -> (i32, Vec<(i32, i32)>) {
        let (lo, hi) = (region.min, region.max);
        let mut changed = 0;
        let mut touched = Vec::new();
        let changes = {
            let filter = filter.map(|wanted| self.biome_filter(wanted));
            let eligible = |biome: u16| {
                biome != target
                    && filter
                        .as_ref()
                        .is_none_or(|matches| matches(world_biomes!(self).name(biome)))
            };
            let mut changes = BTreeMap::<_, BTreeMap<_, _>>::new();
            // Resolve every affected section against the same pre-edit world.
            for &key in columns {
                let Some(chunk) = self.world.chunks.get(&key) else {
                    continue;
                };
                let [base_x, base_z] = [key.0 << 4, key.1 << 4];
                let mut count = 0;
                // Aliases share a palette but still select blocks at their
                // requested coordinates.
                let sections = changes.entry(self.world.chunks.canonical(key)).or_default();
                for sy in (lo[1] >> 4)..=(hi[1] >> 4) {
                    let base_y = sy << 4;
                    let Ok(section) = chunk.section_at(base_y) else {
                        continue;
                    };
                    let block_biomes = chunk.block_biomes_at_y(base_y);
                    let biome_at = |[x, y, z]: [i32; 3]| {
                        if !block_biomes && let Some(biome) = self.zoomed_biome_id([x, y, z]) {
                            biome
                        } else {
                            chunk.biome(x, y, z)
                        }
                    };
                    let mut palette = sections.remove(&base_y);
                    count += edit_section(
                        section,
                        [base_x, base_y, base_z],
                        region,
                        target,
                        biome_at,
                        eligible,
                        &mut palette,
                    );
                    if let Some(palette) = palette {
                        sections.insert(base_y, palette);
                    }
                }
                if count != 0 {
                    changed += count;
                    touched.push(key);
                }
            }
            changes
        };
        for (key, sections) in changes {
            if sections.is_empty() {
                continue;
            }
            self.world.chunks.mutate_chunk(key, |chunk| {
                let chunk = std::sync::Arc::make_mut(chunk);
                for (y, palette) in sections {
                    chunk.install_block_biomes(y, palette);
                }
            });
        }
        (changed, touched)
    }
    fn commit_biome_columns(
        &mut self,
        touched: &std::collections::HashSet<(i32, i32)>,
        columns: &[(i32, i32)],
    ) {
        Game::commit_biome_columns(self, touched, columns);
    }
}

fn edit_section(
    section: &Section,
    [base_x, base_y, base_z]: [i32; 3],
    region: BoundingBox,
    target: u16,
    biome_at: impl Fn([i32; 3]) -> u16,
    eligible: impl Fn(u16) -> bool,
    edited: &mut Option<PalettedContainer>,
) -> i32 {
    let (lo, hi) = (region.min, region.max);
    let span = |axis: usize, base: i32| lo[axis].max(base)..=hi[axis].min(base + 15);
    let mut count = 0;
    for y in span(1, base_y) {
        for z in span(2, base_z) {
            for x in span(0, base_x) {
                if !eligible(biome_at([x, y, z])) {
                    continue;
                }
                let palette = edited.get_or_insert_with(|| {
                    if section.biomes.strategy().kind == horizon_core::paletted::Kind::BlockBiomes {
                        return section.biomes.clone();
                    }
                    let values: [u32; 4096] = std::array::from_fn(|i| {
                        let x = base_x + (i & 15) as i32;
                        let y = base_y + (i >> 8) as i32;
                        let z = base_z + (i >> 4 & 15) as i32;
                        u32::from(biome_at([x, y, z]))
                    });
                    PalettedContainer::from_values(BLOCK_BIOME_STRATEGY, &values)
                });
                let index = ((y & 15) << 8 | (z & 15) << 4 | (x & 15)) as usize;
                if palette.get(index) != u32::from(target) {
                    palette.set(index, u32::from(target));
                    count += 1;
                }
            }
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_client::chunk::Chunk;
    use horizon_core::{
        biome::BiomeZoom,
        chunk_alias::{LevelAlias, RepeatX},
        position::BlockPos,
    };
    use std::sync::Arc;

    #[test]
    #[ignore = "daily"]
    fn fill_preserves_a_resolved_biome_on_the_legacy_quart_boundary() {
        crate::game::native_guest_turn_tests::with_guests(|game| {
            let zoom = BiomeZoom::new(0);
            game.streaming.biome_zoom = zoom;
            let mut chunk = Chunk::empty(0, 0);
            // This quart cell spans [8, 11] horizontally and [64, 67] vertically.
            chunk.set_biome_cell(2, 32, 2, 2);
            game.world.chunks.insert((0, 0), Arc::new(chunk));
            let boundary = (6..14)
                .flat_map(|x| (64..70).flat_map(move |y| (6..14).map(move |z| [x, y, z])))
                .find(|&[x, y, z]| {
                    [x >> 2, y >> 2, z >> 2] != [2, 16, 2]
                        && zoom.quart_at_block(BlockPos::new(x, y, z)) == [2, 16, 2]
                })
                .expect("a block outside the source quart that zooms to it");
            assert_eq!(game.zoomed_biome_id(boundary), Some(2));

            let edit = [4, 70, 4];
            let region = BoundingBox::from_corners(edit, edit);
            assert_eq!(
                game.fill_biomes(&[(0, 0)], region, None, 1),
                (1, vec![(0, 0)])
            );

            assert_eq!(game.zoomed_biome_id(edit), Some(1));
            assert_eq!(game.zoomed_biome_id(boundary), Some(2));

            let target = world_biomes!(game).name(2).to_owned();
            let untouched = [5, 70, 4]; // In the same quart cell as the edited block.
            let noise = |game: &Game<'_>| game.world.chunks[&(0, 0)].quart_source_biome(1, 17, 1);
            assert_eq!(noise(game), 0);
            assert_eq!(game.zoomed_biome_id(untouched), Some(0));
            let outer = game.transaction_open();
            let inner = game.transaction_open();
            assert!(game.set_biome_at(edit, &target));
            game.transaction_close(&inner, true);
            assert_eq!(noise(game), 2);
            assert_eq!(game.zoomed_biome_id(untouched), Some(2));
            game.transaction_close(&outer, false);
            assert_eq!(noise(game), 0);
            assert_eq!(game.zoomed_biome_id(edit), Some(1));
            assert_eq!(game.zoomed_biome_id(untouched), Some(0));

            let edited = game.world.chunks[&(0, 0)].clone();
            game.world.chunks.clear();
            game.world
                .set_alias(LevelAlias::new(Some(Arc::new(RepeatX(1)))));
            game.world.chunks.insert((0, 0), edited);
            let other = world_biomes!(game).name(3).to_owned();
            let alias = [edit[0] + 16, edit[1], edit[2]];
            // An unordered rollback can appear to work if it happens to restore the older value last.
            for _ in 0..16 {
                let tx = game.transaction_open();
                assert!(game.set_biome_at(edit, &target));
                assert!(game.set_biome_at(alias, &other));
                assert_eq!(game.zoomed_biome_id(edit), Some(3));
                assert_eq!(noise(game), 3);
                game.transaction_close(&tx, false);
                assert_eq!(game.zoomed_biome_id(edit), Some(1));
                assert_eq!(game.zoomed_biome_id(untouched), Some(0));
                assert_eq!(noise(game), 0);
            }
        });
    }

    #[test]
    #[ignore = "daily"]
    fn fill_merges_and_counts_edits_to_aliased_biome_sections() {
        crate::game::native_guest_turn_tests::with_guests(|game| {
            game.world.chunks.clear();
            game.world
                .set_alias(LevelAlias::new(Some(Arc::new(RepeatX(1)))));
            let mut chunk = Chunk::empty(0, 0);
            chunk.install_block_biomes(64, PalettedContainer::new(BLOCK_BIOME_STRATEGY, 0));
            game.world.chunks.insert((0, 0), Arc::new(chunk));

            let region = BoundingBox::from_corners([15, 64, 8], [32, 64, 8]);
            assert_eq!(
                game.fill_biomes(&[(0, 0), (1, 0), (2, 0)], region, None, 1),
                (16, vec![(0, 0), (1, 0)])
            );
            for x in 0..16 {
                assert_eq!(game.zoomed_biome_id([x, 64, 8]), Some(1));
            }
            assert_eq!(game.zoomed_biome_id([0, 64, 9]), Some(0));
        });
    }
}
