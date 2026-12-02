module.exports = {
  'AI class and discipline selections reach the prompt and resolve real catalog items': async (ui) => {
    const component = document.querySelector('.main').__vue__
    const names = [
      'Legendary Item with Shield', 'Legendary Item with Absorb',
      'Legendary Item with Alacrity', 'Legendary Item with Critical',
      'Rakata Relic of Focused Retribution', 'Rakata Relic of Serendipitous Assault',
      'Advanced Accuracy Augment 74'
    ]
    let calls = 0
    component.alfeAI.ai.models.generateContent = async ({ contents }) => {
      calls++
      const request = `класса ${component.selectedClass} и дисциплины ${component.selectedDiscipline}, с использованием аугментов рейтинга ${component.selectedAugmentRating}`
      ui.ok(contents.includes(request), 'prompt requests the selected class, discipline and augment rating together')
      for (const name of names) ui.ok(contents.includes(name), 'prompt contains catalog item ' + name)
      return { text: JSON.stringify({ description: 'Catalog selection ' + calls, items: names }) }
    }
    await ui.clickButton('Спросить ИИ')
    const selects = document.querySelectorAll('.user-request select')
    ui.equal(selects[0].options.length, 8, 'all classes selectable')
    for (const classOption of Array.from(selects[0].options)) {
      selects[0].value = classOption.value
      selects[0].dispatchEvent(new Event('change', { bubbles: true }))
      await ui.tick()
      const options = Array.from(selects[1].options)
      ui.equal(options.length, 3, 'three disciplines for ' + classOption.value)
      ui.equal(component.selectedDiscipline, options[0].value, 'class change selects its first discipline')
      for (const option of options) {
        selects[1].value = option.value
        selects[1].dispatchEvent(new Event('change', { bubbles: true }))
        selects[2].selectedIndex = calls % selects[2].options.length
        selects[2].dispatchEvent(new Event('change', { bubbles: true }))
        await ui.tick()
        await ui.clickButton('Отправить')
        const message = component.alfeAI.history[component.alfeAI.history.length - 1]
        ui.equal(message.items.length, names.length, 'all returned catalog names resolve')
        ui.equal(message.response.split('\n')[0], 'Catalog selection ' + calls, 'selected request succeeds')
      }
    }
    ui.equal(calls, 24, 'one local Gemini response for every discipline')
  },

  'AI shows a greeting, reports a failed request and displays the retry': async (ui) => {
    const models = document.querySelector('.main').__vue__.alfeAI.ai.models
    const requestedModels = []
    models.generateContent = async ({ model }) => {
      requestedModels.push(model)
      if (requestedModels.length === 1) throw new Error('Offline test')
      return { text: 'Текстовый ответ для проверки.' }
    }
    await ui.clickButton('Спросить ИИ')
    await ui.waitFor('AI greeting', () => document.querySelector('.ai-response')?.innerText.trim())
    await ui.clickButton('Отправить')
    await ui.waitFor('request failure in chat', () => document.querySelector('.chat')?.innerText.includes('Не удалось'))
    await ui.clickButton('Отправить')
    await ui.waitFor('retry response', () => document.querySelector('.chat')?.innerText.includes('Текстовый ответ для проверки.'))
    ui.equal(requestedModels.length, 2, 'one call per request')
    for (const model of requestedModels) {
      ui.equal(model, 'gemini-3.8-flash', 'requested Gemini model')
    }
  },

  'Clearing AI history discards delayed replies and allows a new request': async (ui) => {
    const models = document.querySelector('.main').__vue__.alfeAI.ai.models
    let finishOld
    let attempts = 0
    models.generateContent = () => {
      attempts++
      return attempts === 1
        ? new Promise(resolve => { finishOld = resolve })
        : Promise.resolve({ text: 'Новый ответ.' })
    }
    await ui.clickButton('Спросить ИИ')
    const send = await ui.waitFor('send button', () => ui.button('Отправить'))
    send.click()
    send.click()
    await ui.tick()
    ui.equal(attempts, 1, 'repeated click while awaiting a reply')
    await ui.clickButton('Очистить историю')
    await ui.clickButton('Отправить')
    await ui.waitFor('new response', () => document.querySelector('.chat')?.innerText.includes('Новый ответ.'))
    finishOld({ text: 'Устаревший ответ.' })
    await ui.tick()
    ui.ok(!document.querySelector('.chat').innerText.includes('Устаревший ответ.'), 'cleared response should stay discarded')
  },

  'Applying an AI reply buys the selected catalog items together or buys nothing': async (ui) => {
    const models = document.querySelector('.main').__vue__.alfeAI.ai.models
    const augment = 'Advanced Accuracy Augment 74'
    const replies = [
      { description: 'Два одинаковых аугмента', items: [augment, augment] },
      { description: 'Другой ответ', items: ['Rakata Adept Device'] },
      { description: 'Неполная рекомендация', items: [augment, 'Неизвестный предмет'] }
    ]
    models.generateContent = async () => ({ text: JSON.stringify(replies.shift()) })
    const store = ui.store()
    await ui.rightClick(ui.shopItem("Intelligence Agent's Helmet"))
    const helmet = store.state.ownedItems[0]
    for (let i = 1; i < 107; i++) await store.dispatch('buyItem', helmet)
    await ui.clickButton('Спросить ИИ')
    await ui.clickButton('Отправить')
    await ui.clickButton('Отправить')
    await ui.clickButton('Отправить')
    await ui.waitFor('all replies', () => document.querySelector('.chat')?.innerText.includes('Неполная рекомендация'))
    const applyButtons = Array.from(document.querySelectorAll('.ai-response button'))
    ui.equal(applyButtons.length, 2, 'only fully resolved recommendations can be applied')
    const balance = store.state.balance
    applyButtons[0].click()
    await ui.tick()
    ui.equal(store.state.ownedItems.length, 107, 'one free slot cannot accept two items')
    ui.equal(store.state.balance, balance, 'failed batch purchase is free')
    await store.dispatch('equipItem', helmet)
    applyButtons[0].click()
    await ui.tick()
    const added = store.state.ownedItems.filter(x => x.name === augment)
    ui.equal(added.length, 2, 'both copies from the selected reply were purchased')
    ui.equal(new Set(added.map(x => x.id)).size, 2, 'each copy has its own ID')
    ui.equal(store.state.balance, balance - 2 * added[0].price, 'successful batch charged once')
    const purchasedBalance = store.state.balance
    const purchasedCount = store.state.ownedItems.length
    ui.ok(applyButtons[0].disabled, 'successfully applied reply disables its button')
    applyButtons[0].click()
    await ui.tick()
    ui.equal(store.state.ownedItems.length, purchasedCount, 'repeated UI action cannot buy the same reply twice')
    ui.equal(store.state.balance, purchasedBalance, 'repeated UI action cannot charge twice')
  }
}
