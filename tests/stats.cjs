module.exports = {
  'Default class bonuses are applied once to total attributes': async (ui) => {
    const store = ui.store()
    // (1150 + 224) * 1.05 and (1035 + 72) * 1.05, rounded up.
    ui.equal(store.getters.buffedMastery, 1443, 'Mastery including datacrons and Mark of Power')
    ui.equal(store.getters.buffedEndurance, 1163, 'Endurance including datacrons and Hunter\'s Boon')
    ui.equal(store.getters.bonusDamageWhite, 304, '1443 * 0.2 * 1.05, rounded up')
    ui.equal(store.getters.bonusDamageYellow, 304, 'Force/Tech damage without extra power')
    ui.equal(store.getters.bonusHealing, 213, '1443 * 0.14 * 1.05, rounded up')
    ui.equal(store.getters.health, 122591, '(105095 + 1163 * 14) * 1.01, rounded up')
  },

  'Mark of Power changes Mastery once before damage and healing': async (ui) => {
    const store = ui.store()
    const mark = store.state.classBuffs.find(x => x.attribute === 'mastery')
    store.commit('activateOrDeactivateClassBuff', mark)
    ui.equal(store.getters.buffedMastery, 1374, 'unbuffed Mastery includes datacrons')
    ui.equal(store.getters.bonusDamageWhite, 289, '1374 * 0.2 * 1.05, rounded up')
    ui.equal(store.getters.bonusHealing, 202, '1374 * 0.14 * 1.05, rounded up')
    store.commit('activateOrDeactivateClassBuff', mark)
    ui.equal(store.getters.bonusDamageWhite, 304, 'Mark is not applied twice to damage')
    ui.equal(store.getters.bonusHealing, 213, 'Mark is not applied twice to healing')
    store.commit('activateOrDeactivateClassBuff', store.state.classBuffs.find(x => x.attribute === 'power'))
    ui.equal(store.getters.bonusDamageWhite, 289, 'Unnatural Might controls only the final damage bonus')
    ui.equal(store.getters.bonusHealing, 203, 'Unnatural Might controls only the final healing bonus')
  },

  'Fortitude Endurance receives the class bonus and health bonus once': async (ui) => {
    const store = ui.store()
    const endurance = store.state.classBuffs.find(x => x.attribute === 'endurance')
    const companion = store.state.companionBuffs.find(x => x.attribute === 'rangedTank')
    store.commit('activateOrDeactivateCompanionBuff', companion)
    ui.equal(store.getters.health, 121377, 'health without the companion bonus')
    store.commit('activateOrDeactivateClassBuff', endurance)
    ui.equal(store.getters.buffedEndurance, 1107, 'unbuffed Endurance includes datacrons')
    ui.equal(store.getters.health, 120593, 'health without either percentage bonus')
    store.commit('activateOrDeactivateStim', store.state.stims.find(x => x.attribute === 'endurance'))
    ui.equal(store.getters.buffedEndurance, 1371, 'Fortitude adds 264 Endurance')
    store.commit('activateOrDeactivateClassBuff', endurance)
    ui.equal(store.getters.buffedEndurance, 1440, '(1035 + 72 + 264) * 1.05, rounded up')
    ui.equal(store.getters.health, 125255, '105095 + 1440 * 14')
    store.commit('activateOrDeactivateCompanionBuff', companion)
    ui.equal(store.getters.health, 126508, 'companion increases total health by 1%')
  },

  'Weapon and Force Tech accuracy include their base chance': async (ui) => {
    const store = ui.store()
    ui.equal(store.getters.accuracyWhitePercent, 101, 'weapon accuracy with the companion bonus')
    ui.equal(store.getters.accuracyYellowPercent, 101, 'Force/Tech accuracy with the companion bonus')
    store.commit('activateOrDeactivateCompanionBuff', store.state.companionBuffs.find(x => x.attribute === 'meleeTank'))
    ui.equal(store.getters.accuracyWhitePercent, 100, 'base weapon accuracy')
    ui.equal(store.getters.accuracyYellowPercent, 100, 'base Force/Tech accuracy')
    store.commit('activateOrDeactivateDisciplineBuff', store.state.disciplineBuffs.find(x => x.attribute === 'accuracy'))
    ui.equal(store.getters.accuracyWhitePercent, 110, 'discipline adds ten percentage points')
    store.commit('activateOrDeactivateStim', store.state.stims.find(x => x.attribute === 'accuracy'))
    ui.equal(store.getters.accuracyWhitePercent.toFixed(2), '111.03', 'Proficient adds accuracy rating')
    ui.equal(store.getters.accuracyYellowPercent.toFixed(2), '111.03', 'both attack types use Proficient')
  },

  'Force Tech power and received healing affect their intended outputs': async (ui) => {
    const store = ui.store()
    store.commit('updateUser', Object.assign({}, store.state.user, { ftPower: 1000 }))
    ui.equal(store.getters.bonusDamageWhite, 304, 'Force/Tech power does not increase weapon damage')
    ui.equal(store.getters.bonusDamageYellow, 545, '(1443 * 0.2 + 1000 * 0.23) * 1.05, rounded up')
    ui.equal(store.getters.bonusHealing, 391, '(1443 * 0.14 + 1000 * 0.17) * 1.05, rounded up')
    store.commit('activateOrDeactivateCompanionBuff', store.state.companionBuffs.find(x => x.attribute === 'healer'))
    ui.equal(store.getters.bonusHealing, 391, 'received healing does not increase outgoing healing')
  },

  'Other percentage buffs add the percentage points in their descriptions': async (ui) => {
    const store = ui.store()
    const critical = store.getters.criticalChancePercent
    store.commit('activateOrDeactivateClassBuff', store.state.classBuffs.find(x => x.attribute === 'critical'))
    ui.equal((critical - store.getters.criticalChancePercent).toFixed(2), '5.00', 'Coordination adds five points')
    store.commit('activateOrDeactivateCompanionBuff', store.state.companionBuffs.find(x => x.attribute === 'rangedDps'))
    ui.equal((critical - store.getters.criticalChancePercent).toFixed(2), '6.00', 'ranged companion adds one point')
    store.commit('activateOrDeactivateGuildBuff', store.state.guildBuffs.find(x => x.attribute === 'critical'))
    ui.equal((critical - store.getters.criticalChancePercent).toFixed(2), '1.00', 'Fortune adds five points')
    store.commit('activateOrDeactivateCompanionBuff', store.state.companionBuffs.find(x => x.attribute === 'meleeDps'))
    ui.equal(store.getters.criticalMultiplierPercent, 50, 'melee companion adds one multiplier point')
    store.commit('activateOrDeactivateDisciplineBuff', store.state.disciplineBuffs.find(x => x.attribute === 'alacrity'))
    store.commit('activateOrDeactivateGuildBuff', store.state.guildBuffs.find(x => x.attribute === 'alacrity'))
    ui.equal(store.getters.alacrityPercent, 8, 'discipline and Zeal add three and five points')
    ui.equal(store.getters.energyRegen.toFixed(2), '5.40', 'alacrity increases energy regeneration')
  },

  'Fortitude and Proficient affect their derived percentages': async (ui) => {
    const block = await ui.waitFor('stim icons', () => {
      const blocks = document.querySelectorAll('.buffs-block')
      return blocks[2] && blocks[2].querySelectorAll('.ability').length === 3 && blocks[2]
    })
    const [proficient, , fortitude] = block.querySelectorAll('.ability')
    const store = ui.store()
    fortitude.click()
    await ui.tick()
    ui.equal(store.getters.buffedDefense, 109, 'Fortitude defense rating')
    ui.equal(store.getters.defensePercent.toFixed(2), '5.28', 'Fortitude defense chance')
    fortitude.click()
    proficient.click()
    await ui.tick()
    ui.equal(store.getters.buffedCritical, 109, 'Proficient critical rating')
    ui.equal(store.getters.criticalMultiplierPercent.toFixed(2), '51.57', 'Proficient critical multiplier')
  },

  'Versatile contributes its power to damage and healing': async (ui) => {
    const store = ui.store()
    const stim = store.state.stims.find(x => x.attribute === 'mastery')
    store.commit('activateOrDeactivateStim', stim)
    ui.equal(store.getters.buffedMastery, 1720, '(1150 + 224 + 264) * 1.05, rounded up')
    ui.equal(store.getters.buffedPower, 109, 'Versatile power')
    ui.equal(store.getters.bonusDamageWhite, 388, 'weapon bonus damage')
    ui.equal(store.getters.bonusDamageYellow, 388, 'Force/Tech bonus damage')
    ui.equal(store.getters.bonusHealing, 273, 'bonus healing')
  },

  'Reset restores defaults and leaves a saved equipped build loadable': async (ui) => {
    const store = ui.store()
    const start = JSON.stringify(store.state.user)
    await ui.rightClick(ui.shopItem("Intelligence Agent's Helmet"))
    const helmet = await ui.waitFor('purchased helmet', () => document.querySelector('.inventory .item-inventory'))
    await ui.rightClick(helmet)
    store.commit('activateOrDeactivateStim', store.state.stims.find(x => x.attribute === 'endurance'))
    store.commit('activateOrDeactivateClassBuff', store.state.classBuffs[0])
    await ui.clickButton('Сохранить билд')
    const input = await ui.waitFor('build name', () => document.querySelector('input[placeholder="Введи имя билда"]'))
    const buildName = 'Reset regression'
    input.value = buildName
    input.dispatchEvent(new Event('input', { bubbles: true }))
    await ui.clickButton('Сохранить')
    await ui.waitFor('saved build', () => !ui.button('Сохранить'))
    await ui.clickButton('Сбросить билд')
    ui.ok(store.state.classBuffs[0].active, 'default class buff should be active')
    ui.equal(store.getters.buffedDefense, 0, 'reset removes Fortitude')
    ui.equal(JSON.stringify(store.state.user), start, 'reset restores base ratings')
    ui.equal(store.state.balance, 2500000000, 'reset restores initial credits')
    ui.equal(store.state.ownedItems.length + store.state.equipment.length + store.state.bindings.length, 0, 'reset removes equipment and modifications')
    await ui.clickButton('Сбросить билд')
    document.querySelector('a[href="#/builds"]').click()
    const link = await ui.waitFor('saved build in list', () => {
      const row = Array.from(document.querySelectorAll('tr')).find(el => el.cells[0].textContent === buildName)
      return row?.querySelector('.actions .link')
    })
    link.click()
    await ui.waitFor('loaded helmet', () => document.querySelector('.equipment .helmet .item-inventory'))
    ui.equal(store.getters.buffedDefense, 109, 'saved stim is restored')
    ui.equal(store.state.classBuffs[0].active, false, 'saved class buff is restored')
  }
}
