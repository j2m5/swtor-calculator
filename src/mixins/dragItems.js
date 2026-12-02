const itemType = 'application/x-swtor-inventory-item'

export default {
  methods: {
    startItemDrag (event, id) {
      if (id === 'empty') return
      event.dataTransfer.effectAllowed = 'move'
      event.dataTransfer.setData(itemType, id)
    },
    allowItemDrop (event, slot) {
      if (slot === 'empty' && event.dataTransfer.types.includes(itemType)) event.preventDefault()
    },
    dropInSlot (event, newIndex) {
      const id = event.dataTransfer.getData(itemType)
      if (!id) return
      event.preventDefault()
      this.$store.commit('moveItem', { id, newIndex })
    }
  }
}
