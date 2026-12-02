module.exports = function createTestUI () {
  const tick = () => new Promise(resolve => setTimeout(resolve, 0))

  async function waitFor (label, read) {
    const deadline = Date.now() + 5000
    do {
      const value = read()
      if (value) return value
      await new Promise(resolve => setTimeout(resolve, 20))
    } while (Date.now() < deadline)
    throw new Error('Timed out waiting for ' + label)
  }

  function button (text) {
    return Array.from(document.querySelectorAll('button')).find(el =>
      el.textContent.trim() === text && el.getClientRects().length > 0
    )
  }

  async function clickButton (text) {
    const el = await waitFor(text, () => button(text))
    el.click()
    await tick()
  }

  async function rightClick (el) {
    el.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, button: 2 }))
    await tick()
  }

  function inventoryItem (id) {
    return document.querySelector('.inventory [data-id="' + id + '"] .item-inventory')
  }

  async function openEditor (el) {
    el.dispatchEvent(new MouseEvent('mouseup', { bubbles: true, ctrlKey: true }))
    await waitFor('item editor', () => document.querySelector('.item-modal.open'))
  }

  function shopItem (name) {
    return Array.from(document.querySelectorAll('.vendor .list-items .item')).find(el => el.innerText.trim() === name)
  }

  function equal (actual, expected, label) {
    if (actual !== expected) throw new Error(label + ': expected ' + expected + ', got ' + actual)
  }

  function ok (value, label) {
    if (!value) throw new Error(label)
  }

  function fitsAcross (element, label) {
    const { left, right, width } = element.getBoundingClientRect()
    const available = document.documentElement.clientWidth
    ok(width > 0 && left >= -1 && right <= available + 1,
      label + ' spans ' + Math.round(left) + '..' + Math.round(right) + ' in a ' + available + 'px viewport')
  }

  function inView (element, label) {
    fitsAcross(element, label)
    const { top, bottom } = element.getBoundingClientRect()
    ok(top >= -1 && bottom <= document.documentElement.clientHeight + 1, label + ' is clipped vertically')
  }

  function checkFixedLayout () {
    equal(document.body.clientWidth, 1500, 'calculator width')
    equal(document.body.clientHeight, 745, 'calculator height')
    const shop = document.querySelector('.vendor').getBoundingClientRect()
    const gear = document.querySelector('.main').getBoundingClientRect()
    const bag = document.querySelector('.inventory').getBoundingClientRect()
    equal(shop.width, 288, 'shop including padding')
    equal(gear.width, 820, 'equipment including borders')
    equal(bag.width, 390, 'inventory width')
    ok(shop.right <= gear.left + 1 && gear.right <= bag.left + 1, 'shop, equipment and inventory share one row')
  }

  function scrollToEnd (content, label, thumbColor) {
    const panel = content.closest('.scrolly')
    ok(panel, label + ' has a custom scrollbar')
    const viewport = panel.querySelector('.scrolly-viewport')
    const bar = panel.querySelector('.scrolly-bar.axis-y')
    panel.dispatchEvent(new MouseEvent('mouseenter'))
    ok(bar.offsetHeight > 0 && viewport.scrollHeight > viewport.clientHeight, label + ' has scrollable content')
    equal(getComputedStyle(bar, '::before').backgroundColor, thumbColor, label + ' thumb color')
    const previousTop = viewport.scrollTop
    panel.dispatchEvent(new WheelEvent('wheel', { deltaY: 32, cancelable: true, bubbles: true }))
    ok(viewport.scrollTop > previousTop, label + ' responds to the wheel')
    const startY = bar.getBoundingClientRect().top + 2
    bar.dispatchEvent(new MouseEvent('mousedown', { clientY: startY, button: 0, bubbles: true }))
    window.dispatchEvent(new MouseEvent('mousemove', { clientY: startY + viewport.clientHeight, buttons: 1 }))
    window.dispatchEvent(new MouseEvent('mouseup'))
    equal(viewport.scrollTop, viewport.scrollHeight - viewport.clientHeight, label + ' thumb reaches the end')
  }

  const store = () => document.querySelector('.main').__vue__.$store
  return { tick, waitFor, button, clickButton, rightClick, inventoryItem, openEditor, shopItem, equal, ok, fitsAcross, inView, checkFixedLayout, scrollToEnd, store }
}
