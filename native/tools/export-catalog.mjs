// Maintenance utility only. Rust embeds the checked-in JSON and never runs Node.
import { readFile, writeFile } from 'node:fs/promises'
import vm from 'node:vm'

const root = new URL('../../', import.meta.url)
const names = ['emptyItems', 'rakata', 'ears', 'legendaries', 'relics', 'augments', 'armorings', 'mods', 'enhancements', 'crystals']
const items = []
for (const name of names) {
  const text = await readFile(new URL(`src/data/equipment/${name}.js`, root), 'utf8')
  items.push(...vm.runInNewContext(text.replace('export default', '')))
}
if (items.length !== 176) throw new Error(`Expected 176 records, found ${items.length}`)
const buffs = []
for (const [name, group] of [['classBuffs', 'class'], ['companionBuffs', 'companion'], ['stims', 'stim'], ['datacrons', 'misc'], ['disciplineBuffs', 'misc'], ['guildBuffs', 'misc']]) {
  const text = await readFile(new URL(`src/data/${name}.js`, root), 'utf8')
  buffs.push(...vm.runInNewContext(text.replace('export default', '')).map(buff => ({ ...buff, group })))
}
if (buffs.length !== 18) throw new Error(`Expected 18 buffs, found ${buffs.length}`)
for (const [filename, records] of [['catalog', items], ['buffs', buffs]]) {
  const serialized = JSON.stringify(records, null, 2) + '\n'
  const target = new URL(`native/data/${filename}.json`, root)
  if (process.argv.includes('--check')) {
    const checkedIn = (await readFile(target, 'utf8')).replace(/\r\n/g, '\n')
    if (checkedIn !== serialized) throw new Error(`Embedded ${filename} differs from original tables`)
    console.log(`All ${records.length} ${filename} records match original tables, including order and optional fields.`)
  } else {
    await writeFile(target, serialized)
    console.log(`Exported ${records.length} ${filename} records`)
  }
}
