module.exports = {
  'Calculator panels, bonuses and inventory actions fit the window': async (ui) => {
    ui.checkFixedLayout()
    for (const selector of ['.nav', '.vendor .item', '.buffs .ability', '.stats', '.equipment', '.inventory .cell', '.db button']) {
      const elements = document.querySelectorAll(selector)
      ui.ok(elements.length, 'missing ' + selector)
      for (const element of elements) ui.fitsAcross(element, selector)
    }
    ui.equal(document.documentElement.scrollWidth, document.documentElement.clientWidth, 'page width')
    const save = ui.button('Сохранить билд')
    ui.inView(save, 'save in the desktop window')
    save.scrollIntoView({ block: 'center' })
    const rect = save.getBoundingClientRect()
    ui.ok(save.contains(document.elementFromPoint(rect.x + rect.width / 2, rect.y + rect.height / 2)), 'save is reachable')
  },

  'The vendor catalog scrolls with the original blue thumb': async (ui) => {
    const rows = document.querySelectorAll('.vendor .list-items')
    ui.scrollToEnd(rows[0], 'vendor', 'rgb(0, 61, 118)')
    ui.inView(rows[rows.length - 1].querySelector('.item'), 'last vendor item')
  },

  'Opening a bonus tooltip or inventory help keeps the page within the window': async (ui) => {
    for (const selector of ['.buffs .ability', '.helper']) {
      const reference = document.querySelector(selector)
      reference.scrollIntoView({ block: 'center' })
      reference.dispatchEvent(new MouseEvent('mouseover', { bubbles: true }))
      const tip = await ui.waitFor('visible tooltip', () => document.querySelector('.popper[x-placement]'))
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))
      ui.fitsAcross(tip, 'tooltip for ' + selector)
      ui.equal(document.documentElement.scrollWidth, document.documentElement.clientWidth, 'page width with tooltip')
      reference.dispatchEvent(new MouseEvent('mouseout', { bubbles: true, relatedTarget: document.body }))
      await ui.waitFor('tooltip closes', () => !tip.getClientRects().length)
    }
  },

  'Alfe keeps the conversation and its controls inside the window': async (ui) => {
    const models = document.querySelector('.main').__vue__.alfeAI.ai.models
    models.generateContent = async () => ({ text: 'Строка длинного ответа.\n'.repeat(80) })
    await ui.clickButton('Спросить ИИ')
    await ui.waitFor('AI dialog', () => ui.button('Закрыть'))
    ui.inView(document.querySelector('.user-request').closest('.vfm-content'), 'AI dialog')
    await ui.clickButton('Отправить')
    await ui.waitFor('reply', () => document.querySelector('.chat').innerText.includes('Строка длинного ответа.'))
    ui.inView(ui.button('Отправить'), 'send')
    ui.inView(ui.button('Закрыть'), 'close')
    const reply = Array.from(document.querySelectorAll('.ai-response')).pop()
    ui.scrollToEnd(reply, 'AI history', 'rgb(40, 147, 183)')
    const bottom = reply.getBoundingClientRect().bottom
    ui.ok(bottom > 0 && bottom <= document.querySelector('.user-request').getBoundingClientRect().top + 1, 'last line is visible above the form')
    ui.inView(ui.button('Закрыть'), 'close after scrolling the reply')
  },

  'Saved build actions stay beside a long build name': async (ui) => {
    const name = 'LongBuildName'.repeat(12)
    const store = ui.store()
    const key = 'layout-long-name-' + innerWidth
    const data = JSON.parse(JSON.stringify(store.state))
    for (let i = 0; i < 25; i++) {
      await store.dispatch('saveBuild', { name: 'Build ' + i, key: 'scroll-list-' + i, data })
    }
    await store.dispatch('saveBuild', { name, key, data })
    document.querySelector('.nav a[href$="/builds"]').click()
    const row = await ui.waitFor('saved build', () => Array.from(document.querySelectorAll('tr')).find(el => el.cells[0].textContent === name && el.cells[1].textContent === key))
    ui.scrollToEnd(row, 'build list', 'rgb(14, 54, 98)')
    for (const action of row.querySelectorAll('.actions .link')) ui.inView(action, action.textContent)
    ui.equal(document.documentElement.scrollWidth, document.documentElement.clientWidth, 'builds page width')
    row.querySelector('.actions .link:last-child').click()
    await ui.clickButton('Отменить')
  },

  'Eternity Vault keeps all five symbols per row and both calibration controls visible': async (ui) => {
    document.querySelector('.nav a[href$="/operations"]').click()
    const link = await ui.waitFor('Eternity Vault', () => document.querySelector('.utilities-list a'))
    link.click()
    await ui.waitFor('pylon controls', () => ui.button('Вправо (Центр)'))
    const cells = document.querySelectorAll('.matrix-item')
    ui.equal(cells[4].offsetTop, cells[0].offsetTop, 'five columns in the preview')
    ui.ok(cells[5].offsetTop > cells[0].offsetTop, 'next preview row')
    for (const element of document.querySelectorAll('.matrix, .pylon button')) ui.fitsAcross(element, 'pylon')
    await ui.clickButton('Режим вращения пилона')
    ui.fitsAcross(document.querySelector('.rotation-info'), 'rotation instructions')
  },

  'The item editor shows the selected shell and the installed augment values': async (ui) => {
    const name = "Intelligence Agent's Helmet"
    await ui.rightClick(ui.shopItem(name))
    await ui.rightClick(ui.shopItem('Advanced Accuracy Augment 74'))
    const [helmet, augment] = ui.store().state.ownedItems
    const cell = ui.inventoryItem(helmet.id)
    cell.scrollIntoView({ block: 'center' })
    await ui.openEditor(cell)
    ui.equal(document.querySelector('.item-modal .modal-header .item').innerText.trim(), name, 'shell label')
    ui.inView(document.querySelector('.item-modal.open .modal-top'), 'editor close control')
    await ui.rightClick(ui.inventoryItem(augment.id))
    ui.equal(document.querySelector('.item-modal .augment .item').innerText.trim(), '+144 +108 +144', 'installed augment')
  }
}
