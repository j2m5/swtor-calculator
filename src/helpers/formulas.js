export function calculatePercentFromRating (rating, cap, divisor, level = 80) {
  const x = (1 - (0.01 / cap))
  const y = ((rating / level) / divisor)
  return (cap * (1 - Math.pow(x, y))) * 100
}

export function calculateRatingFromPercent (percent, cap, divisor, level = 80) {
  return (Math.log(1 - (percent / 100) / cap) / Math.log(1 - 0.01 / cap)) * level * divisor
}

export function calculateEnergyRegen (base, percent) {
  return base * (1 + (percent) / 100)
}

export function calculateHealth (base, endurance, healthBonus = 0) {
  // Endurance already includes attribute buffs; only the total health bonus remains.
  return (base + endurance * 14) * (1 + healthBonus)
}

export function calculateBonusDamageOrHealing (mastery, power, coefficientMastery, coefficientPower, bonus = 0, forceTechPower = 0) {
  const masteryResult = mastery * coefficientMastery
  const powerResult = (power + forceTechPower) * coefficientPower
  // Mastery and Power are final attributes, before the bonus to damage/healing.
  return (masteryResult + powerResult) * (1 + bonus)
}
