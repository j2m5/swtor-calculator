import equipmentLimits from '@/data/equipmentLimits'
import { calculateStats } from '@/helpers/calculations'

const limits = new Map(equipmentLimits.map(item => [item.category, item.limit]))

function restoreEquipment (saved, items) {
  const equippedIds = new Set()
  const counts = new Map()
  const equipment = []
  for (const entry of saved) {
    const item = entry && items.get(entry.id)
    if (!item || equippedIds.has(item.id) || !limits.has(item.category)) continue
    const count = counts.get(item.category) || 0
    if (count >= limits.get(item.category)) continue
    equipment.push(item)
    equippedIds.add(item.id)
    counts.set(item.category, count + 1)
  }
  return equipment
}

function restoreBuffs (defaults, saved) {
  return defaults.map(buff => {
    const previous = saved.find(entry => entry && entry.attribute === buff.attribute)
    return previous && typeof previous.active === 'boolean' ? { ...buff, active: previous.active } : buff
  })
}

// Recover locations from older saves without rewriting the IndexedDB record.
export function restoreSavedBuild (data, defaults) {
  if (!data || !Array.isArray(data.ownedItems)) throw new Error('В сохранённом билде отсутствует список предметов')
  const items = new Map()
  for (const item of data.ownedItems) {
    if (item && item.id != null && item.id !== 'empty' && !items.has(item.id)) items.set(item.id, item)
  }
  const equipment = restoreEquipment(data.equipment || [], items)
  const equippedIds = new Set(equipment.map(item => item.id))
  const placedIds = new Set(equippedIds)
  const occupiedComponents = new Set()
  const bindings = (data.bindings || []).filter(binding => {
    if (!binding) return false
    const parent = items.get(binding.itemId)
    const modification = items.get(binding.modificationId)
    const component = `${binding.itemId}:${binding.category}`
    if (!parent || !modification || !Array.isArray(parent.components) ||
      !parent.components.includes(binding.category) || modification.category !== binding.category ||
      placedIds.has(modification.id) || occupiedComponents.has(component)) return false
    placedIds.add(modification.id)
    occupiedComponents.add(component)
    return true
  })
  const savedSlots = data.inventory || []
  const numberSlots = defaults.inventory.length
  const inventory = Array.from({ length: numberSlots }, (_, index) => {
    const id = savedSlots[index]
    if (!items.has(id) || placedIds.has(id)) return 'empty'
    placedIds.add(id)
    return id
  })
  let free = inventory.indexOf('empty')
  // Old purchases could overwrite the last cell. Keep even the excess items accessible.
  for (const id of [...savedSlots.slice(numberSlots), ...items.keys()]) {
    if (!items.has(id) || placedIds.has(id)) continue
    placedIds.add(id)
    if (free === -1) {
      inventory.push(id)
    } else {
      inventory[free] = id
      free = inventory.indexOf('empty', free + 1)
    }
  }
  let user = defaults.user
  for (const item of equipment) user = calculateStats(user, item)
  for (const binding of bindings) {
    if (equippedIds.has(binding.itemId)) user = calculateStats(user, items.get(binding.modificationId))
  }
  const restored = {
    ...defaults, inventory, ownedItems: Array.from(items.values()), equipment, bindings, user,
    balance: Number.isFinite(data.balance) ? data.balance : defaults.balance,
    vendorComment: data.vendorComment ?? defaults.vendorComment
  }
  for (const key of ['classBuffs', 'companionBuffs', 'stims', 'guildBuffs', 'disciplineBuffs', 'datacrons']) {
    restored[key] = restoreBuffs(defaults[key], data[key] || [])
  }
  return restored
}
