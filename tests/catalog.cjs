module.exports = {
  'Every catalog item adds its listed stats and removing it restores the original values': async (ui) => {
    const shop = document.querySelector('.vendor').__vue__
    const catalog = shop.equipment
    const store = shop.$store
    const base = { ...store.state.user }
    const statNames = {
      Mastery: 'mastery', Endurance: 'endurance', Power: 'power', 'ForceTech Power': 'ftPower',
      'Alacrity Rating': 'alacrity', 'Accuracy Rating': 'accuracy', 'Critical Rating': 'critical',
      'Shield Rating': 'shield', 'Absorption Rating': 'absorb', 'Defense Rating': 'defense'
    }
    const equipmentSlots = new Set(['helmet', 'chest', 'gloves', 'wrist', 'waist', 'legs', 'boots', 'ear', 'implant', 'relic', 'mainhand', 'offhand'])

    function checkStats (pieces, label) {
      const expected = { ...base }
      for (const piece of pieces) {
        if (!piece.statmodifiers) continue
        for (const field of piece.statmodifiers.split(',')) {
          const [name, value] = field.trim().split(':')
          ui.ok(statNames[name], 'unmapped catalog stat ' + name)
          expected[statNames[name]] += Number(value)
        }
      }
      for (const key of Object.keys(expected)) ui.equal(store.state.user[key], expected[key], label + ' ' + key)
    }

    await shop.$router.push('/operations')
    ui.ok(catalog.length > 0, 'catalog is populated')
    for (const item of catalog) {
      store.commit('resetBuild')
      if (equipmentSlots.has(item.category)) {
        await store.dispatch('buyItem', item)
        const [piece] = store.state.ownedItems
        ui.ok(await store.dispatch('equipItem', piece), 'equip ' + item.name)
        checkStats([item], item.name)
        ui.ok(await store.dispatch('dropItem', piece), 'remove ' + item.name)
      } else {
        const shell = catalog.find(piece => equipmentSlots.has(piece.category) && piece.components?.includes(item.category))
        ui.ok(shell, 'compatible shell for ' + item.name)
        await store.dispatch('buyItems', [shell, item])
        const [piece, modification] = store.state.ownedItems
        ui.ok(await store.dispatch('equipItem', piece), 'equip shell for ' + item.name)
        store.commit('updateModifiableItem', piece)
        ui.ok(await store.dispatch('insertItem', modification), 'insert ' + item.name)
        checkStats([shell, item], item.name)
        ui.ok(await store.dispatch('extractItem', modification), 'extract ' + item.name)
        checkStats([shell], 'after extracting ' + item.name)
        ui.ok(await store.dispatch('dropItem', piece), 'remove shell for ' + item.name)
      }
      checkStats([], 'after removing ' + item.name)
    }
  }
}
