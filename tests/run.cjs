const fs = require('fs')
const path = require('path')
const { app, BrowserWindow, protocol, session } = require('electron')
const createTestUI = require('./ui.cjs')

const cache = path.resolve(__dirname, '../node_modules/.cache')
const dist = path.resolve(process.argv[2] || path.join(cache, 'swtor-regression-app'))
const profile = path.join(cache, 'swtor-regression-profile')
fs.mkdirSync(profile, { recursive: true })
app.setPath('userData', profile)
app.disableHardwareAcceleration()
protocol.registerSchemesAsPrivileged([{ scheme: 'app', privileges: { standard: true, secure: true } }])

async function run () {
  const testSession = session.fromPartition('swtor-regressions')
  testSession.protocol.registerFileProtocol('app', (request, reply) => {
    const file = path.resolve(dist, '.' + decodeURIComponent(new URL(request.url).pathname))
    reply(file.startsWith(dist + path.sep) ? { path: file } : { error: -6 })
  })
  testSession.webRequest.onBeforeRequest({ urls: ['http://*/*', 'https://*/*'] }, (_, done) => done({ cancel: true }))
  const window = new BrowserWindow({
    show: false,
    width: 1550,
    height: 820,
    webPreferences: { session: testSession, nodeIntegration: false, contextIsolation: true, backgroundThrottling: false }
  })
  window.removeMenu()
  let errors
  window.webContents.on('console-message', (_, level, message) => {
    if (level >= 3) errors.push(message)
  })

  let failed = 0
  const scenarios = Object.entries({
    ...require('./stats.cjs'),
    ...require('./inventory.cjs'),
    ...require('./catalog.cjs'),
    ...require('./assistant.cjs'),
    ...require('./operations.cjs'),
    ...require('./layout.cjs')
  })
  for (const size of [[1024, 640], [1680, 900]]) {
    scenarios.push(['Fixed calculator layout in a ' + size.join('x') + ' browser viewport', ui => ui.checkFixedLayout(), size])
  }
  for (const [name, scenario, size] of scenarios) {
    errors = []
    try {
      if (size) window.setContentSize(...size)
      await window.loadURL('app://./index.html')
      await window.webContents.executeJavaScript(`
        (async () => {
          const ui = (${createTestUI})()
          await ui.waitFor('calculator', () => ui.button('Спросить ИИ') && document.querySelector('.vendor .item') && document.querySelector('.inventory .cell'))
          await (${scenario})(ui)
        })()
      `)
      if (errors.length) throw new Error(errors.join('\n'))
      console.log('PASS', name)
    } catch (error) {
      failed++
      console.error('FAIL', name, '\n ', error.message)
    }
  }
  console.log(scenarios.length + ' scenarios, ' + failed + ' failed')
  return Number(failed > 0)
}

app.whenReady().then(run).then(code => app.exit(code)).catch(error => {
  console.error(error)
  app.exit(1)
})
