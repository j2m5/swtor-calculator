module.exports = {
  'Vendor category and rating filters lead to the same boots in the bag and equipment': async (ui) => {
    const tag = async name => {
      const option = await ui.waitFor(name, () => Array.from(document.querySelectorAll('.typeahead-badges .tags-input-badge')).find(el => el.textContent.trim() === name))
      option.dispatchEvent(new MouseEvent('mousedown', { bubbles: true, cancelable: true }))
      await ui.tick()
    }
    const name = "Rakata Force Lord's Boots"
    await tag('Boots')
    ui.ok(ui.shopItem(name) && !ui.shopItem("Intelligence Agent's Helmet"), 'category filter')
    await tag('344')
    ui.ok(ui.shopItem(name) && !ui.shopItem("Intelligence Agent's Boots"), 'rating combined with category')
    await ui.rightClick(ui.shopItem(name))
    const boots = ui.store().state.ownedItems[0]
    await ui.rightClick(ui.inventoryItem(boots.id))
    const equipped = document.querySelector('.equipment .boots [data-id]')
    ui.equal(equipped.dataset.id, boots.id, 'equipped boot ID')
    ui.equal(ui.store().state.user.alacrity, 640, 'equipped boot rating')
    await ui.rightClick(equipped.querySelector('.item-inventory'))
    ui.equal(ui.store().state.user.alacrity, 0, 'removing boots reverses the rating')
    document.querySelector('.clear-filter').click()
    await ui.tick()
    ui.ok(ui.shopItem("Intelligence Agent's Helmet"), 'clearing filters restores the catalog')
  },

  'Dragging an inventory item moves only that item to an empty cell and survives saving': async (ui) => {
    const store = ui.store()
    for (const name of ["Intelligence Agent's Helmet", "Intelligence Agent's Bracers", 'Advanced Accuracy Augment 74']) {
      await ui.rightClick(ui.shopItem(name))
    }
    const [helmet, bracers, augment] = store.state.ownedItems
    const drag = async (item, destination) => {
      const source = ui.inventoryItem(item.id).closest('[draggable="true"]')
      const target = document.querySelector('.inventory [data-slot="' + destination + '"]')
      const dataTransfer = new DataTransfer()
      source.dispatchEvent(new DragEvent('dragstart', { bubbles: true, dataTransfer }))
      target.dispatchEvent(new DragEvent('dragover', { bubbles: true, cancelable: true, dataTransfer }))
      target.dispatchEvent(new DragEvent('drop', { bubbles: true, cancelable: true, dataTransfer }))
      source.dispatchEvent(new DragEvent('dragend', { bubbles: true, dataTransfer }))
      await ui.tick()
    }
    await drag(helmet, 3)
    ui.equal(store.state.inventory[3], helmet.id, 'dropped item at destination')
    await drag(helmet, 1)
    const expected = JSON.stringify(['empty', bracers.id, augment.id, helmet.id])
    ui.equal(JSON.stringify(store.state.inventory.slice(0, 4)), expected, 'other cells keep their items')
    await store.dispatch('saveBuild', { key: 'dragged', name: 'Moved equipment', data: JSON.parse(JSON.stringify(store.state)) })
    await store.dispatch('loadBuild', 'dragged')
    ui.equal(JSON.stringify(store.state.inventory.slice(0, 4)), expected, 'saved item locations')
    ui.equal(ui.inventoryItem(helmet.id).closest('.cell').dataset.slot, '3', 'rendered location after loading')
  },

  'Insufficient credits reject a single or batch purchase without spending or adding items': async (ui) => {
    const store = ui.store()
    const record = JSON.parse(JSON.stringify(store.state))
    record.balance = 21
    await store.dispatch('saveBuild', { key: 'last-credits', name: 'Limited credits', data: record })
    await store.dispatch('loadBuild', 'last-credits')
    const item = document.querySelector('.vendor').__vue__.equipment[0]
    ui.equal(await store.dispatch('buyItems', [item, item]), false, 'batch rejected')
    ui.equal(store.state.balance, 21, 'no partial charge')
    ui.equal(store.state.ownedItems.length, 0, 'no partial purchase')
    await ui.rightClick(ui.shopItem(item.name))
    ui.equal(store.state.balance, 0, 'exact balance pays once')
    await ui.rightClick(ui.shopItem(item.name))
    ui.equal(store.state.balance, 0, 'failed purchase preserves balance')
    ui.equal(store.state.inventory.filter(id => id !== 'empty').length, 1, 'only the affordable item exists')
    ui.ok(document.body.innerText.includes('Недостаточно кредитов'), 'shop explains the insufficient balance')
  },

  'A repaired build counts only legal equipment and attached modifications once': async (ui) => {
    const store = ui.store()
    const name = "Rakata Force Lord's Helmet"
    await ui.rightClick(ui.shopItem(name))
    await ui.rightClick(ui.shopItem(name))
    await ui.rightClick(ui.shopItem('Advanced Accuracy Augment 74'))
    const [helmet, spare, augment] = store.state.ownedItems
    const data = JSON.parse(JSON.stringify(store.state))
    data.equipment = [helmet, helmet, spare, augment, { ...helmet, id: 'missing' }]
    data.ownedItems.push({ ...helmet })
    data.bindings = [{ itemId: helmet.id, category: 'augment', modificationId: augment.id }]
    data.user.accuracy = 9999
    await store.dispatch('saveBuild', { key: 'stale-totals', name: 'Old equipment snapshot', data })
    await store.dispatch('loadBuild', 'stale-totals')
    ui.equal(store.state.equipment.length, 1, 'only one helmet is equipped')
    ui.equal(store.state.ownedItems.length, 3, 'one record per item ID')
    ui.equal(store.state.inventory.filter(id => id !== 'empty').join(), spare.id, 'second helmet is accessible in the bag')
    ui.equal(store.state.user.accuracy, 748, '640 from helmet and 108 from augment')
    ui.equal(store.state.user.mastery, 2425, '1150 base plus 1275 from helmet')
    const equipped = await ui.waitFor('restored helmet in equipment', () => document.querySelector('.equipment .helmet .item-inventory'))
    await ui.rightClick(equipped)
    ui.equal(store.state.user.accuracy, 0, 'removing repaired gear restores the base stat')
  },

  'Opening an older build restores missing fields from defaults instead of the previous character': async (ui) => {
    const store = ui.store()
    const data = JSON.parse(JSON.stringify(store.state))
    delete data.guildBuffs
    data.classBuffs = data.classBuffs.filter(buff => buff.attribute !== 'critical')
    await store.dispatch('saveBuild', { key: 'old-buffs', name: 'Old bonuses', data })
    store.commit('activateOrDeactivateGuildBuff', store.state.guildBuffs[0])
    await store.dispatch('loadBuild', 'old-buffs')
    ui.equal(store.state.guildBuffs[0].active, false, 'other build guild bonus is cleared')
    ui.ok(store.state.classBuffs.some(buff => buff.attribute === 'critical' && buff.active), 'missing class bonus inherits its default')
    ui.ok(Number.isFinite(store.getters.criticalChancePercent), 'all derived stats can render')
  },

  'The save dialog rejects a blank name and saves a double-click only once': async (ui) => {
    const store = ui.store()
    const initialCount = await store.dispatch('getCountBuilds')
    await ui.clickButton('Сохранить билд')
    const input = document.querySelector('input[placeholder="Введи имя билда"]')
    const save = ui.button('Сохранить')
    input.value = '   '
    input.dispatchEvent(new Event('input', { bubbles: true }))
    save.click()
    await ui.tick()
    ui.equal(await store.dispatch('getCountBuilds'), initialCount, 'blank name is not saved')
    input.value = 'Мой билд'
    input.dispatchEvent(new Event('input', { bubbles: true }))
    save.click()
    save.click()
    await ui.waitFor('save dialog closes', () => !ui.button('Сохранить'))
    ui.equal(await store.dispatch('getCountBuilds'), initialCount + 1, 'one save per confirmation')
  },

  'Full inventory allows purchases after equipping and rejects overflowing transfers without side effects': async (ui) => {
    const store = ui.store()
    const helmetName = "Intelligence Agent's Helmet"
    await ui.rightClick(ui.shopItem(helmetName))
    const helmet = store.state.ownedItems.find(x => x.name === helmetName)
    for (let i = 1; i < 108; i++) {
      await store.dispatch('buyItem', helmet)
    }
    await ui.tick()
    ui.equal(store.state.inventory.filter(x => x !== 'empty').length, 108, 'all cells occupied')
    await ui.rightClick(ui.inventoryItem(helmet.id))
    ui.equal(store.state.inventory.filter(x => x === 'empty').length, 1, 'equipping frees one cell')
    const count = store.state.ownedItems.length
    const balance = store.state.balance
    await ui.rightClick(ui.shopItem('Advanced Accuracy Augment 74'))
    ui.equal(store.state.ownedItems.length, count + 1, 'purchase uses freed cell')
    const augment = store.state.ownedItems.find(x => x.category === 'augment')
    ui.equal(store.state.balance, balance - augment.price, 'successful purchase charges once')
    await ui.openEditor(document.querySelector('.equipment .helmet .item-inventory'))
    await ui.rightClick(ui.inventoryItem(augment.id))
    ui.equal(store.state.bindings.length, 1, 'augment inserted')
    await ui.rightClick(ui.shopItem(helmetName))
    ui.equal(store.state.inventory.includes('empty'), false, 'inventory is full again')
    const snapshot = () => {
      const { inventory, ownedItems, equipment, bindings, user, balance } = store.state
      return JSON.stringify({ inventory, ownedItems, equipment, bindings, user, balance })
    }
    const before = snapshot()
    await ui.rightClick(ui.shopItem(helmetName))
    ui.ok(snapshot() === before, 'full inventory rejects purchase without mutation')
    await ui.rightClick(document.querySelector('.equipment .helmet .item-inventory'))
    ui.ok(snapshot() === before, 'full inventory rejects unequip without mutation')
    await ui.rightClick(document.querySelector('.item-modal.open .modal-content .augment .item'))
    ui.ok(snapshot() === before, 'full inventory rejects extraction without mutation')
  },

  'Deleting an open shell closes its editor and preserves normal augment insertion and extraction': async (ui) => {
    const store = ui.store()
    for (const name of ["Intelligence Agent's Helmet", "Intelligence Agent's Bracers", 'Advanced Accuracy Augment 74']) await ui.rightClick(ui.shopItem(name))
    const helmet = store.state.ownedItems.find(x => x.category === 'helmet')
    const bracers = store.state.ownedItems.find(x => x.category === 'wrist')
    const augment = store.state.ownedItems.find(x => x.category === 'augment')
    await ui.openEditor(ui.inventoryItem(helmet.id))
    ui.inventoryItem(helmet.id).dispatchEvent(new MouseEvent('mouseup', { bubbles: true, altKey: true }))
    await ui.clickButton('Удалить')
    await ui.waitFor('deleted shell editor closes', () => !document.querySelector('.item-modal.open'))
    ui.equal(Object.keys(store.state.modifiableItem).length, 0, 'deleted shell is no longer editable')
    await ui.rightClick(ui.inventoryItem(augment.id))
    ui.equal(store.state.bindings.length, 0, 'augment cannot bind to deleted shell')
    ui.equal(store.state.inventory.filter(x => x === augment.id).length, 1, 'augment remains in exactly one cell')
    await ui.openEditor(ui.inventoryItem(bracers.id))
    await ui.rightClick(ui.inventoryItem(augment.id))
    ui.equal(store.state.bindings.length, 1, 'normal insertion creates one binding')
    ui.equal(store.state.bindings[0].itemId, bracers.id, 'binding targets surviving shell')
    ui.equal(store.state.inventory.includes(augment.id), false, 'inserted augment leaves inventory')
    await ui.rightClick(document.querySelector('.item-modal.open .modal-content .augment .item'))
    ui.equal(store.state.bindings.length, 0, 'normal extraction removes binding')
    ui.equal(store.state.inventory.filter(x => x === augment.id).length, 1, 'extracted augment has one cell')
    ui.equal(store.state.ownedItems.filter(x => x.id === augment.id).length, 1, 'augment is never duplicated')
    ui.equal(store.state.ownedItems.some(x => x.id === helmet.id), false, 'deleted shell stays deleted')
  },

  'Loading a legacy build repairs duplicate locations and dangling bindings while retaining valid equipment and stats': async (ui) => {
    const store = ui.store()
    for (const name of ["Intelligence Agent's Helmet", "Intelligence Agent's Bracers", 'Advanced Accuracy Augment 74']) await ui.rightClick(ui.shopItem(name))
    const helmet = store.state.ownedItems.find(x => x.category === 'helmet')
    const bracers = store.state.ownedItems.find(x => x.category === 'wrist')
    const augment = store.state.ownedItems.find(x => x.category === 'augment')
    await ui.openEditor(ui.inventoryItem(helmet.id))
    await ui.rightClick(ui.inventoryItem(augment.id))
    await ui.rightClick(ui.inventoryItem(helmet.id))
    await ui.rightClick(ui.shopItem('Advanced Accuracy Augment 74'))
    const looseAugment = store.state.ownedItems.find(x => x.category === 'augment' && x.id !== augment.id)
    const data = JSON.parse(JSON.stringify(store.state))
    const user = JSON.stringify(data.user)
    data.bindings.push({ itemId: 'missing-shell', category: 'augment', modificationId: looseAugment.id })
    data.inventory = Array(108).fill('empty')
    data.inventory[0] = looseAugment.id
    data.inventory[1] = looseAugment.id
    await store.dispatch('saveBuild', { key: 'inventory-legacy-regression', name: 'Synthetic legacy inventory regression', data })
    await store.dispatch('loadBuild', 'inventory-legacy-regression')
    await ui.tick()
    ui.equal(store.state.ownedItems.length, 4, 'all owned items survive repair')
    ui.equal(store.state.equipment.length, 1, 'valid equipped shell is retained once')
    ui.equal(store.state.equipment[0].id, helmet.id, 'correct shell remains equipped')
    ui.equal(store.state.bindings.length, 1, 'dangling binding is removed')
    ui.equal(store.state.bindings[0].modificationId, augment.id, 'valid augment binding survives')
    ui.equal(store.state.bindings[0].itemId, helmet.id, 'valid binding target survives')
    ui.equal(store.state.inventory.filter(x => x === bracers.id).length, 1, 'lost loose item is restored')
    ui.equal(store.state.inventory.filter(x => x === looseAugment.id).length, 1, 'duplicate inventory ID is retained once')
    ui.equal(store.state.inventory.filter(x => x !== 'empty').length, 2, 'equipped and bound IDs have no inventory cells')
    ui.equal(store.state.inventory.length, 108, 'inventory retains its capacity')
    ui.equal(JSON.stringify(store.state.user), user, 'valid equipment stats are preserved')
  },

  'An overfilled legacy build keeps every item accessible until it is back within capacity': async (ui) => {
    const store = ui.store()
    await ui.rightClick(ui.shopItem("Intelligence Agent's Helmet"))
    const data = JSON.parse(JSON.stringify(store.state))
    const template = data.ownedItems[0]
    data.ownedItems = Array.from({ length: 109 }, (_, i) => ({ ...template, id: 'legacy-' + i }))
    data.inventory = data.ownedItems.slice(0, 108).map(item => item.id)
    data.inventory[107] = 'legacy-108'
    await store.dispatch('saveBuild', { key: 'overfilled', name: 'Overfilled legacy build', data })
    await store.dispatch('loadBuild', 'overfilled')
    await ui.tick()
    ui.equal(document.querySelectorAll('.inventory .item-inventory').length, 109, 'all legacy items are reachable')
    ui.scrollToEnd(document.querySelector('.inventory .cell:last-child'), 'overfilled inventory', 'rgb(0, 61, 118)')
    const rightmost = document.querySelector('.inventory [data-slot="107"] .item-inventory')
    const cell = rightmost.getBoundingClientRect()
    ui.ok(rightmost.contains(document.elementFromPoint(cell.x + cell.width / 2, cell.y + cell.height / 2)), 'scrollbar leaves the rightmost inventory items clickable')
    ui.equal(new Set(store.state.inventory).size, 109, 'each item appears once')
    ui.equal(await store.dispatch('buyItem', template), false, 'overfilled bag rejects further purchases')
    await store.dispatch('equipItem', store.state.ownedItems[0])
    ui.equal(store.state.inventory.length, 108, 'recovering an item removes the extra cell')
    ui.ok(store.state.inventory.includes('legacy-107'), 'previously displaced helmet is still visible')
    ui.equal(await store.dispatch('buyItem', template), false, 'the remaining 108 cells are full')
    await store.dispatch('deleteItem', store.state.ownedItems[1])
    ui.equal(await store.dispatch('buyItem', template), true, 'a newly free cell can be used again')
  }
}
