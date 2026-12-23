use crate::game::Game;
use horizon_client::chunk::{BLOCK_BIOME_STRATEGY, Section};
use horizon_client::command::Context;
use horizon_core::bounding_box::BoundingBox;
use horizon_core::paletted::PalettedContainer;
use horizon_gameplay::commands::{fillbiome::FillbiomeHost, host::R};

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
        let changes = {
            let filter = filter.map(|wanted| self.biome_filter(wanted));
            let eligible = |biome| {
                biome != target
                    && filter
                        .as_ref()
                        .is_none_or(|matches| matches(world_biomes!(self).name(biome)))
            };
            let mut changes = Vec::new();
            // Resolve every affected section against the same pre-edit world.
            for &key in columns {
                let Some(chunk) = self.world.chunks.get(&key) else {
                    continue;
                };
                let [base_x, base_z] = [key.0 << 4, key.1 << 4];
                let mut count = 0;
                let mut sections = Vec::new();
                for sy in (lo[1] >> 4)..=(hi[1] >> 4) {
                    let base_y = sy << 4;
                    let Ok(section) = chunk.section_at(base_y) else {
                        continue;
                    };
                    let block_biomes = chunk.block_biomes_at_y(base_y);
                    let biome_at = |[x, y, z]| {
                        if !block_biomes && let Some(biome) = self.zoomed_biome_id([x, y, z]) {
                            biome
                        } else {
                            chunk.biome(x, y, z)
                        }
                    };
                    if let Some((edited, palette)) = edit_section(
                        section,
                        [base_x, base_y, base_z],
                        region,
                        target,
                        biome_at,
                        eligible,
                    ) {
                        count += edited;
                        sections.push((base_y, palette));
                    }
                }
                if count != 0 {
                    changes.push((key, count, sections));
                }
            }
            changes
        };
        let mut changed = 0;
        let mut touched = Vec::with_capacity(changes.len());
        for (key, count, sections) in changes {
            self.world.chunks.mutate_chunk(key, |chunk| {
                let chunk = std::sync::Arc::make_mut(chunk);
                for (y, palette) in sections {
                    chunk.install_block_biomes(y, palette);
                }
            });
            changed += count;
            touched.push(key);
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
) -> Option<(i32, PalettedContainer)> {
    let (lo, hi) = (region.min, region.max);
    let span = |axis: usize, base: i32| lo[axis].max(base)..=hi[axis].min(base + 15);
    let mut count = 0;
    let mut edited = None;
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
                let index = (y & 15) << 8 | (z & 15) << 4 | (x & 15);
                palette.set(index as usize, u32::from(target));
                count += 1;
            }
        }
    }
    edited.map(|palette| (count, palette))
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_client::chunk::Chunk;
    use horizon_core::{biome::BiomeZoom, position::BlockPos};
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
        });
    }
}
