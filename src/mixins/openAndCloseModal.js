export default {
  methods: {
    openItemModal (item) {
      const ownedItem = this.$store.state.ownedItems.find(ownedItem => ownedItem.id === item.id)
      if (!ownedItem || !Array.isArray(ownedItem.components)) {
        this.$toast.warning('Этот предмет нельзя модифицировать')
        return
      }
      this.$store.commit('updateModifiableItem', ownedItem)
    },
    closeItemModal () {
      this.$store.commit('updateModifiableItem', {})
    }
  }
}
