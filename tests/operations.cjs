module.exports = {
  'Eternity Vault rotates, rejects a mismatch, completes, protects committed rows, and resets': async (ui) => {
    document.querySelector('.nav a[href$="/operations"]').click()
    const vaultLink = await ui.waitFor('Eternity Vault', () => document.querySelector('.utilities-list a'))
    vaultLink.click()
    await ui.waitFor('calibration controls', () => ui.button('Вправо (Центр)'))
    const root = document.querySelector('.ev-wrapper')
    root.__vue__.pylon = {
      firstCol: ['red', 'purple', 'white', 'red'],
      secondCol: ['red', 'purple', 'white', 'purple'],
      thirdCol: ['red', 'purple', 'white', 'red']
    }
    await ui.tick()

    const matrix = root.querySelectorAll('.matrix-item')
    const symbol = index => matrix[index].querySelector('img').src
    ui.equal(new Set([2, 5, 9, 15, 19, 22].map(symbol)).size, 6, 'all six preview symbols are distinct')
    const bottomCenter = () => root.querySelectorAll('.pylon-col')[1].children[3].querySelector('img').src
    const activeRow = () => root.querySelector('.current-row h1').textContent.trim()
    ui.equal(bottomCenter(), symbol(19), 'starting purple symbol')
    await ui.clickButton('Режим вращения пилона')
    await ui.clickButton('Вправо')
    ui.equal(bottomCenter(), symbol(15), 'right rotation advances purple to white')
    await ui.clickButton('Фиксация')
    ui.equal(activeRow(), '4', 'mismatched row stays active')
    await ui.clickButton('Влево')
    await ui.clickButton('Влево')
    ui.equal(bottomCenter(), symbol(22), 'left rotations reach red')
    await ui.clickButton('Фиксация')
    ui.equal(activeRow(), '3', 'matching row advances')

    const calibrationButtons = row => Array.from(root.querySelectorAll('.pylon-calibration-col'))
      .flatMap(column => Array.from(column.children[row].querySelectorAll('button')))
    await ui.clickButton('Режим калибровки пилона')
    const locked = calibrationButtons(3)
    ui.equal(locked.length, 4, 'four calibration buttons for one row')
    ui.ok(locked.every(button => button.disabled), 'fixed row is locked on both sides')
    ui.ok(calibrationButtons(2).every(button => !button.disabled), 'active row can still be calibrated')
    await ui.clickButton('Режим вращения пилона')
    for (let row = 3; row > 0; row--) {
      ui.equal(activeRow(), String(row), 'remaining active row')
      await ui.clickButton('Фиксация')
    }
    ui.equal(root.querySelector('.current-row').textContent.trim(), 'Пилон собран', 'completion message')
    ui.ok(!ui.button('Фиксация') && !ui.button('Влево') && !ui.button('Вправо'), 'rotation ends after the last row')
    await ui.clickButton('Сброс')
    ui.equal(activeRow(), '4', 'reset starts on the bottom row')
    ui.ok(ui.button('Фиксация') && ui.button('Влево') && ui.button('Вправо'), 'rotation is available after reset')
    await ui.clickButton('Режим калибровки пилона')
    ui.ok(calibrationButtons(3).every(button => !button.disabled), 'reset unlocks the row')
  }
}
