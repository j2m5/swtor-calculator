import Vue from 'vue'
import Vuex from 'vuex'
import {
  activateOrDeactivateBuff,
  generateKey,
  getBuffValue as buff,
  getItem,
  getRandomVendorComment,
  isEquipable,
  isEquipped,
  isEquippedItem
} from '@/helpers'
import {
  calculateBonusDamageOrHealing as calcBonus,
  calculateEnergyRegen as calcRegen,
  calculateHealth,
  calculatePercentFromRating as calc
} from '@/helpers/formulas'
import { calculateStats } from '@/helpers/calculations'
import { restoreSavedBuild } from '@/helpers/inventory'
import { db } from '@/database'
import modifiers from '@/data/math'
import classBuffs from '@/data/classBuffs'
import companionBuffs from '@/data/companionBuffs'
import datacrons from '@/data/datacrons'
import stims from '@/data/stims'
import guildBuffs from '@/data/guildBuffs'
import disciplineBuffs from '@/data/disciplineBuffs'

Vue.use(Vuex)

const rows = 12
const cols = 9
const numberSlots = rows * cols

const defaultState = {
  inventory: Array(numberSlots).fill('empty'),
  ownedItems: [],
  modifiableItem: {},
  bindings: [],
  equipment: [],
  vendorComment: null,
  balance: 2500000000,
  user: {
    mastery: 1150,
    endurance: 1035,
    power: 0,
    ftPower: 0,
    accuracy: 0,
    alacrity: 0,
    critical: 0,
    shield: 0,
    absorb: 0,
    defense: 0
  },
  datacrons,
  companionBuffs,
  classBuffs,
  stims,
  guildBuffs,
  disciplineBuffs
}

function createDefaultState () {
  // The defaults are plain data, including nested stim values and buff flags.
  return JSON.parse(JSON.stringify(defaultState))
}

const basePercents = {
  accuracy: {
    white: 100,
    yellow: 100
  },
  alacrity: 0,
  shield: 5,
  absorb: 20,
  defense: 5,
  criticalChance: 5,
  criticalMultiplier: 50
}

const baseValues = {
  mastery: 1150,
  endurance: 1035,
  health: 105095,
  energyRegen: 5
}

const bonusDamageOrHealing = {
  damage: {
    mastery: 0.2,
    power: 0.23
  },
  healing: {
    mastery: 0.14,
    power: 0.17
  }
}

const store = new Vuex.Store({
  state: createDefaultState(),
  getters: {
    buffedMastery (state) {
      const datacron = buff(state.datacrons.find(x => x.attribute === 'mastery'))
      const stim = buff(state.stims.find(x => x.attribute === 'mastery')).mastery || 0
      const classBuff = buff(state.classBuffs.find(x => x.attribute === 'mastery'))
      return Math.ceil((state.user.mastery + datacron + stim) * (1 + classBuff))
    },
    buffedEndurance (state) {
      const datacron = buff(state.datacrons.find(x => x.attribute === 'endurance'))
      const stim = buff(state.stims.find(x => x.attribute === 'endurance')).endurance || 0
      const classBuff = buff(state.classBuffs.find(x => x.attribute === 'endurance'))
      return Math.ceil((state.user.endurance + datacron + stim) * (1 + classBuff))
    },
    buffedAccuracy (state) {
      const stim = buff(state.stims.find(x => x.attribute === 'accuracy')).accuracy || 0
      return state.user.accuracy + stim
    },
    buffedCritical (state) {
      const stim = buff(state.stims.find(x => x.attribute === 'accuracy')).critical || 0
      return state.user.critical + stim
    },
    buffedDefense (state) {
      const stim = buff(state.stims.find(x => x.attribute === 'endurance')).defense || 0
      return state.user.defense + stim
    },
    buffedPower (state) {
      const stim = buff(state.stims.find(x => x.attribute === 'mastery')).power || 0
      return state.user.power + stim
    },
    alacrityPercent (state) {
      const alacrity = modifiers.find(x => x.attribute === 'alacrity')
      const discipline = buff(state.disciplineBuffs.find(x => x.attribute === 'alacrity')) * 100
      const guild = buff(state.guildBuffs.find(x => x.attribute === 'alacrity')) * 100
      return basePercents.alacrity + calc(state.user.alacrity, alacrity.cap, alacrity.divisor) + discipline + guild
    },
    accuracyWhitePercent (state, getters) {
      const accuracy = modifiers.find(x => x.attribute === 'accuracy')
      const companionBuff = buff(state.companionBuffs.find(x => x.attribute === 'meleeTank')) * 100
      const discipline = buff(state.disciplineBuffs.find(x => x.attribute === 'accuracy')) * 100
      return basePercents.accuracy.white + calc(getters.buffedAccuracy, accuracy.cap, accuracy.divisor) + companionBuff + discipline
    },
    accuracyYellowPercent (state, getters) {
      const accuracy = modifiers.find(x => x.attribute === 'accuracy')
      const companionBuff = buff(state.companionBuffs.find(x => x.attribute === 'meleeTank')) * 100
      const discipline = buff(state.disciplineBuffs.find(x => x.attribute === 'accuracy')) * 100
      return basePercents.accuracy.yellow + calc(getters.buffedAccuracy, accuracy.cap, accuracy.divisor) + companionBuff + discipline
    },
    criticalChancePercent (state, getters) {
      const mastery = modifiers.find(x => x.attribute === 'mastery')
      const critical = modifiers.find(x => x.attribute === 'critical')
      const fromMastery = calc(getters.buffedMastery, mastery.cap, mastery.divisor)
      const fromCritical = calc(getters.buffedCritical, critical.cap, critical.divisor)
      const companionBuff = buff(state.companionBuffs.find(x => x.attribute === 'rangedDps')) * 100
      const classBuff = buff(state.classBuffs.find(x => x.attribute === 'critical')) * 100
      const guildBuff = buff(state.guildBuffs.find(x => x.attribute === 'critical')) * 100
      return basePercents.criticalChance + fromMastery + fromCritical + companionBuff + classBuff + guildBuff
    },
    criticalMultiplierPercent (state, getters) {
      const critical = modifiers.find(x => x.attribute === 'critical')
      const companionBuff = buff(state.companionBuffs.find(x => x.attribute === 'meleeDps')) * 100
      return basePercents.criticalMultiplier + calc(getters.buffedCritical, critical.cap, critical.divisor) + companionBuff
    },
    defensePercent (state, getters) {
      const defense = modifiers.find(x => x.attribute === 'defense')
      return basePercents.defense + calc(getters.buffedDefense, defense.cap, defense.divisor)
    },
    shieldPercent (state) {
      const shield = modifiers.find(x => x.attribute === 'shield')
      return basePercents.shield + calc(state.user.shield, shield.cap, shield.divisor)
    },
    absorbPercent (state) {
      const absorb = modifiers.find(x => x.attribute === 'absorb')
      return basePercents.absorb + calc(state.user.absorb, absorb.cap, absorb.divisor)
    },
    energyRegen (state, getters) {
      return calcRegen(baseValues.energyRegen, getters.alacrityPercent)
    },
    health (state, getters) {
      const healthBonus = buff(state.companionBuffs.find(x => x.attribute === 'rangedTank'))
      const result = calculateHealth(baseValues.health, getters.buffedEndurance, healthBonus)
      return Math.ceil(result)
    },
    bonusDamageWhite (state, getters) {
      const bonus = buff(state.classBuffs.find(x => x.attribute === 'power'))
      const result = calcBonus(getters.buffedMastery, getters.buffedPower, bonusDamageOrHealing.damage.mastery, bonusDamageOrHealing.damage.power, bonus)
      return Math.ceil(result)
    },
    bonusDamageYellow (state, getters) {
      const bonus = buff(state.classBuffs.find(x => x.attribute === 'power'))
      const result = calcBonus(getters.buffedMastery, getters.buffedPower, bonusDamageOrHealing.damage.mastery, bonusDamageOrHealing.damage.power, bonus, state.user.ftPower)
      return Math.ceil(result)
    },
    bonusHealing (state, getters) {
      const bonus = buff(state.classBuffs.find(x => x.attribute === 'power'))
      const result = calcBonus(getters.buffedMastery, getters.buffedPower, bonusDamageOrHealing.healing.mastery, bonusDamageOrHealing.healing.power, bonus, state.user.ftPower)
      return Math.ceil(result)
    }
  },
  mutations: {
    updateState (state, payload) {
      for (const payloadKey in payload) {
        for (const stateKey in state) {
          if (payloadKey === stateKey) {
            state[stateKey] = payload[payloadKey]
          }
        }
      }
    },
    updateSlot (state, payload) {
      const index = state.inventory.findIndex(x => x === 'empty')
      if (index !== -1 && !state.inventory.includes(payload.id)) state.inventory.splice(index, 1, payload.id)
    },
    clearSlot (state, payload) {
      const index = state.inventory.indexOf(payload.id)
      if (index === -1) return
      if (state.inventory.length > numberSlots) {
        // Move the last recovered item into the freed cell until the bag is back to its normal size.
        const lastItem = state.inventory.pop()
        if (index < state.inventory.length) state.inventory.splice(index, 1, lastItem)
      } else {
        state.inventory.splice(index, 1, 'empty')
      }
    },
    addItem (state, payload) {
      state.ownedItems.push(payload)
    },
    deleteItem (state, payload) {
      if (payload >= 0 && payload < state.ownedItems.length) state.ownedItems.splice(payload, 1)
    },
    resetBuild (state) {
      Object.assign(state, createDefaultState())
    },
    bindItem (state, payload) {
      state.bindings.push(payload)
    },
    unbindItem (state, payload) {
      if (payload >= 0 && payload < state.bindings.length) state.bindings.splice(payload, 1)
    },
    moveItem (state, { id, newIndex }) {
      const oldIndex = state.inventory.indexOf(id)
      if (id === 'empty' || oldIndex === -1 || !Number.isInteger(newIndex) || state.inventory[newIndex] !== 'empty') return
      state.inventory.splice(oldIndex, 1, 'empty')
      state.inventory.splice(newIndex, 1, id)
    },
    updateOwnedItems (state, payload) {
      state.ownedItems = payload
    },
    updateModifiableItem (state, payload) {
      state.modifiableItem = payload
    },
    updateEquipment (state, payload) {
      const [item, action] = payload
      if (action === 'equip') {
        state.equipment.splice(state.equipment.length, 0, item)
      }
      if (action === 'drop') {
        const index = state.equipment.findIndex(x => x.id === item.id)
        if (index !== -1) state.equipment.splice(index, 1)
      }
    },
    updateVendorComment (state, payload) {
      state.vendorComment = payload
    },
    calculateBalance (state, payload) {
      state.balance -= payload
    },
    updateUser (state, payload) {
      state.user = payload
    },
    activateOrDeactivateDatacronBuff (state, payload) {
      const index = state.datacrons.findIndex(x => x.attribute === payload.attribute)
      activateOrDeactivateBuff(payload, state.datacrons, index)
    },
    activateOrDeactivateCompanionBuff (state, payload) {
      const index = state.companionBuffs.findIndex(x => x.attribute === payload.attribute)
      activateOrDeactivateBuff(payload, state.companionBuffs, index)
    },
    activateOrDeactivateClassBuff (state, payload) {
      const index = state.classBuffs.findIndex(x => x.attribute === payload.attribute)
      activateOrDeactivateBuff(payload, state.classBuffs, index)
    },
    activateOrDeactivateStim (state, payload) {
      const index = state.stims.findIndex(x => x.attribute === payload.attribute)
      activateOrDeactivateBuff(payload, state.stims, index)
    },
    activateOrDeactivateGuildBuff (state, payload) {
      const index = state.guildBuffs.findIndex(x => x.attribute === payload.attribute)
      activateOrDeactivateBuff(payload, state.guildBuffs, index)
    },
    activateOrDeactivateDisciplineBuff (state, payload) {
      const index = state.disciplineBuffs.findIndex(x => x.attribute === payload.attribute)
      activateOrDeactivateBuff(payload, state.disciplineBuffs, index)
    }
  },
  actions: {
    buyItem ({ dispatch }, payload) {
      return dispatch('buyItems', [payload])
    },
    buyItems ({ commit, state }, payload) {
      if (!Array.isArray(payload) || !payload.length ||
        payload.some(item => !item || typeof item.category !== 'string' || !Number.isFinite(item.price) || item.price < 0) ||
        state.inventory.filter(id => id === 'empty').length < payload.length) return false
      const totalPrice = payload.reduce((sum, item) => sum + item.price, 0)
      if (totalPrice > state.balance) return false
      const newItems = payload.map(item => Object.assign({}, item, { id: generateKey(32) }))
      newItems.forEach(item => {
        commit('addItem', item)
        commit('updateSlot', item)
      })
      commit('calculateBalance', totalPrice)
      getRandomVendorComment('onBuy')
      return true
    },
    equipItem ({ commit, state }, payload) {
      const item = getItem(payload && payload.id)
      if (!item || !state.inventory.includes(item.id) || !isEquipable(item.category) ||
        isEquipped(item.category) || isEquippedItem(item) ||
        state.bindings.some(binding => binding.modificationId === item.id)) return false
      const modifications = state.bindings.filter(binding => binding.itemId === item.id).map(binding => getItem(binding.modificationId))
      if (modifications.some(modification => !modification)) return false
      commit('updateEquipment', [item, 'equip'])
      modifications.forEach(modification => commit('updateUser', calculateStats(state.user, modification)))
      const user = calculateStats(state.user, item)
      commit('updateUser', user)
      commit('clearSlot', item)
      return true
    },
    dropItem ({ commit, state }, payload) {
      const item = getItem(payload && payload.id)
      if (!item || !isEquippedItem(item) || state.inventory.includes(item.id) || !state.inventory.includes('empty')) return false
      const modifications = state.bindings.filter(binding => binding.itemId === item.id).map(binding => getItem(binding.modificationId))
      if (modifications.some(modification => !modification)) return false
      commit('updateSlot', item)
      modifications.forEach(modification => commit('updateUser', calculateStats(state.user, modification, 'sub')))
      const user = calculateStats(state.user, item, 'sub')
      commit('updateUser', user)
      commit('updateEquipment', [item, 'drop'])
      return true
    },
    insertItem ({ commit, state }, payload) {
      const item = getItem(payload && payload.id)
      const parent = getItem(state.modifiableItem.id)
      if (!item || !parent || !Array.isArray(parent.components) || !parent.components.includes(item.category) ||
        !state.inventory.includes(item.id) || isEquippedItem(item) ||
        state.bindings.some(binding => binding.modificationId === item.id ||
          (binding.itemId === parent.id && binding.category === item.category))) return false
      const binding = {
        itemId: parent.id,
        category: item.category,
        modificationId: item.id
      }
      commit('bindItem', binding)
      if (isEquippedItem(parent)) {
        const user = calculateStats(state.user, item)
        commit('updateUser', user)
      }
      commit('clearSlot', item)
      return true
    },
    extractItem ({ commit, state }, payload) {
      const item = getItem(payload && payload.id)
      const parent = getItem(state.modifiableItem.id)
      if (!item || !parent || state.inventory.includes(item.id) || !state.inventory.includes('empty')) return false
      const index = state.bindings.findIndex(binding => binding.itemId === parent.id && binding.modificationId === item.id)
      if (index === -1) return false
      commit('updateSlot', item)
      if (isEquippedItem(parent)) {
        const user = calculateStats(state.user, item, 'sub')
        commit('updateUser', user)
      }
      commit('unbindItem', index)
      return true
    },
    deleteItem ({ commit, state }, payload) {
      const item = getItem(payload && payload.id)
      if (!item || !state.inventory.includes(item.id) || isEquippedItem(item) ||
        state.bindings.some(binding => binding.modificationId === item.id)) return false
      const bindings = state.bindings.filter(binding => binding.itemId === item.id)
      bindings.forEach(binding => {
        commit('unbindItem', state.bindings.indexOf(binding))
        commit('deleteItem', state.ownedItems.findIndex(modification => modification.id === binding.modificationId))
      })
      commit('deleteItem', state.ownedItems.findIndex(ownedItem => ownedItem.id === item.id))
      commit('clearSlot', item)
      if (state.modifiableItem.id === item.id) commit('updateModifiableItem', {})
      return true
    },
    async getCountBuilds () {
      try {
        return await db.builds.count()
      } catch (e) {
        throw new Error(e)
      }
    },
    async saveBuild ({ commit }, payload) {
      try {
        return await db.builds.add(payload)
      } catch (e) {
        throw new Error(e)
      }
    },
    async loadBuild ({ commit }, payload) {
      const build = await db.builds.where('key').equals(payload).first()
      if (!build) throw new Error('Билд с таким ключом не найден')
      commit('updateState', restoreSavedBuild(build.data, createDefaultState()))
      return `Билд "${build.name}" успешно загружен`
    },
    async deleteBuild ({ commit }, payload) {
      try {
        await db.builds.where('key').equals(payload).delete()

        return 'Билд удален'
      } catch (e) {
        throw new Error(e)
      }
    }
  }
})

export default store
