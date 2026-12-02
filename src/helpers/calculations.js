import { transformStats } from '@/helpers/index'

export function calculateStats (user, item, action = 'add') {
  if (!item.statmodifiers) return user
  const result = { ...user }
  for (const entry of transformStats(item.statmodifiers).split(',')) {
    const [alias, amount] = entry.split(':')
    if (Object.prototype.hasOwnProperty.call(user, alias)) {
      result[alias] += action === 'sub' ? -Number(amount) : Number(amount)
    }
  }
  return result
}
