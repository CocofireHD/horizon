"""Distinguish an omitted consumable sound from an explicitly saved sound."""

GROUP = 'consumable sound save'


def cases(cmd, setup):
    pos = '5 220 5'
    modify = (f'/item modify block {pos} container.0 '
              '{type:"minecraft:set_components",components:{"minecraft:consumable":')
    read = f'/data get block {pos} Items[0].components."minecraft:consumable"'
    return [
        *setup(f'/setblock {pos} minecraft:dispenser',
               f'/item replace block {pos} container.0 with minecraft:written_book 2'),
        cmd(modify + '{sound:"entity.generic.eat"}}}', expect_result=1),
        cmd(read),
        cmd(modify + '{}}}', expect_result=1),
        cmd(read),
        cmd(modify + '{sound:"minecraft:entity.generic.drink"}}}', expect_result=1),
        cmd(read),
        *setup(f'/setblock {pos} minecraft:air'),
    ]
