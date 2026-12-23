"""Validate explicit tables against the command's available loot parameters."""

GROUP = 'loot command context'


def cases(cmd, setup):
    item = '{type:"minecraft:item",name:"minecraft:stick"}'
    nested_pig = '{type:"minecraft:loot_table",value:"minecraft:entities/pig"}'
    simple = '{type:"minecraft:entity",pools:[{rolls:1,entries:[' + item + ']}]}'
    nested = '{pools:[{rolls:1,entries:[' + nested_pig + ']}]}'
    guarded = ('{pools:[{rolls:1,condition:{type:"minecraft:killed_by_player"},'
               'entries:[' + nested_pig + ']}]}')
    guarded_entry = ('{pools:[{rolls:1,entries:[{type:"minecraft:item",name:"minecraft:stick",'
                     'condition:{type:"minecraft:killed_by_player"},modifier:{'
                     'type:"minecraft:apply_bonus",enchantment:"minecraft:fortune",'
                     'formula:"minecraft:ore_drops"}}]}]}')
    compact_and = ('{pools:[{rolls:0,condition:{type:"minecraft:all_of",'
                   'terms:{type:"minecraft:killed_by_player"}},entries:[' + nested_pig + ']}]}')
    compact_or = ('{pools:[{rolls:0,condition:{type:"minecraft:any_of",'
                  'terms:{type:"minecraft:survives_explosion"}},entries:[' + nested_pig + ']}]}')
    enchantments = ('{type:"minecraft:set_enchantments",enchantments:{"minecraft:sharpness":'
                    '{type:"minecraft:from_float",input:{type:"minecraft:enchantment_level",amount:1.0}}}}')
    copy_data = ('{type:"minecraft:copy_custom_data",source:"block_entity",'
                 'ops:[{source:"x",target:"x",op:"replace"}]}')
    return [
        cmd('/loot give @s loot minecraft:entities/pig'),
        cmd('/loot give @s fish minecraft:entities/pig 3 220 3'),
        cmd(f'/loot give @s loot {nested}'),
        cmd(f'/loot give @s fish {nested} 3 220 3'),
        cmd(f'/loot give @s loot {simple}', expect_result=1),
        cmd(f'/loot give @s fish {simple} 3 220 3', expect_result=1),
        cmd(f'/loot give @s loot {guarded}', expect_result=0),
        cmd(f'/loot give @s loot {guarded_entry}'),
        cmd(f'/loot give @s loot {compact_and}', expect_result=0),
        cmd(f'/loot give @s loot {compact_or}'),
        cmd(f'/loot give @s loot {{pools:[],modifier:{enchantments}}}'),
        cmd(f'/loot give @s loot {{pools:[],modifier:{copy_data}}}'),
        *setup('/scoreboard objectives add loot_cb dummy', '/scoreboard players set #loot loot_cb 17'),
        cmd(f'/execute store result score #loot loot_cb run loot give @s loot {nested}'),
        cmd('/scoreboard players get #loot loot_cb', expect_result=17),
        *setup('/scoreboard players set #loot loot_cb 17'),
        cmd('/execute as @s store success score #loot loot_cb run loot give @s loot minecraft:entities/pig'),
        cmd('/scoreboard players get #loot loot_cb', expect_result=17),
        *setup('/scoreboard objectives remove loot_cb', '/clear @s minecraft:stick'),
    ]
