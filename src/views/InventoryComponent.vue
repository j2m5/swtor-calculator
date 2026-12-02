<template>
  <div class="inventory-main">
    <h3>Инвентарь</h3>
    <scrolly class="scrollbar inventory-scroll" :parentScroll="false">
      <scrolly-viewport>
        <div class="inventory">
          <div
            v-for="(slot, key) in inventory" :key="key" :data-slot="key" class="cell"
            @dragstart="startItemDrag($event, slot)"
            @dragover="allowItemDrop($event, slot)"
            @drop="dropInSlot($event, key)">
            <item-popper
              v-if="getItem(slot)"
              :item="getItem(slot)"
              :data-id="slot"
              reference-class="item-inventory"
              class="cell-content"
              draggable="true"
              @add-item="equipOrInsert(getItem(slot))"
              @modify-item="openItemModal"
              @delete-item="confirmDeletion($event)"
            />
          </div>
        </div>
      </scrolly-viewport>
      <scrolly-bar axis="y" class="clickable" />
    </scrolly>
    <div class="credits balance">{{ balance }}</div>
    <div class="helper-wrapper">
      <helper-popper />
    </div>
    <div class="db">
      <the-button btn-text="Сохранить билд" @btn-click="enterNameModal = true" />
      <the-button btn-text="Сбросить билд" @btn-click="resetBuild" />
    </div>
    <confirm-modal
      :visible="confirmModal"
      action-text="Удалить предмет?"
      confirm-btn-text="Удалить"
      reject-btn-text="Отменить"
      @confirm="del(confirmData)"
      @reject="clearData"
    />
    <the-modal :visible="enterNameModal">
      <template #header>
        <div>Сохранить билд</div>
      </template>
      <template #main>
        <the-text-input v-model="enterName" placeholder="Введи имя билда" />
      </template>
      <template #footer>
        <div class="flex-container flex-center-axis-x flex-center-axis-y">
          <the-button btn-text="Сохранить" :disabled="saving" @btn-click="saveBuild" />
          <the-button btn-text="Закрыть" @btn-click="closeEnterNameModal" />
        </div>
      </template>
    </the-modal>
    <the-modal :visible="enterKeyModal">
      <template #header>
        <div>Загрузить билд</div>
      </template>
      <template #main>
        <the-text-input v-model="enterKey" placeholder="Введи уникальный ключ билда" />
      </template>
      <template #footer>
        <div class="flex-container flex-center-axis-x flex-center-axis-y">
          <the-button btn-text="Загрузить" @btn-click="loadBuild" />
          <the-button btn-text="Закрыть" @btn-click="closeEnterKeyModal" />
        </div>
      </template>
    </the-modal>
  </div>
</template>

<script>
import getItem from '@/mixins/getItem'
import dragItems from '@/mixins/dragItems'
import openAndCloseModal from '@/mixins/openAndCloseModal'
import { mapState } from 'vuex'
import { Scrolly, ScrollyViewport, ScrollyBar } from 'vue-scrolly'
import {
  isEquipable,
  isEquipped,
  isNotEmptyObject,
  isAlreadyBoundToItem,
  isAlreadyBusySlot,
  isNotAllowedItem,
  generateKey,
  getRandomVendorComment
} from '@/helpers'
const ItemPopper = () => import('@/components/specific/ItemPopper')
const HelperPopper = () => import('@/components/specific/HelperPopper')
const ConfirmModal = () => import('@/components/specific/ConfirmModal')
const TheModal = () => import('@/components/generic/TheModal')
const TheButton = () => import('@/components/generic/TheButton')
const TheTextInput = () => import('@/components/generic/TheTextInput')
export default {
  name: 'InventoryComponent',
  components: {
    Scrolly,
    ScrollyViewport,
    ScrollyBar,
    ItemPopper,
    HelperPopper,
    ConfirmModal,
    TheModal,
    TheButton,
    TheTextInput
  },
  mixins: [getItem, openAndCloseModal, dragItems],
  data () {
    return {
      enterNameModal: false,
      enterKeyModal: false,
      confirmModal: false,
      enterName: '',
      saving: false,
      enterKey: '',
      confirmData: {},
      btnText: 'Копировать ключ'
    }
  },
  computed: mapState(['inventory', 'balance', 'modifiableItem']),
  methods: {
    async equipOrInsert (item) {
      if (isEquipable(item.category)) {
        if (isEquipped(item.category)) {
          this.$toast.warning('Предмет этого типа уже экипирован, снимите его чтобы одеть другой')
          return
        }
        const equipped = await this.$store.dispatch('equipItem', item)
        if (!equipped) this.$toast.warning('Не удалось экипировать предмет')
      } else {
        if (isNotEmptyObject(this.modifiableItem)) {
          if (isNotAllowedItem(item.category)) {
            this.$toast.warning('Ты не можешь вставить модификацию этого типа в текущий предмет')
            return
          }
          if (isAlreadyBoundToItem(item)) {
            this.$toast.warning('Этот предмет уже привязан к экипировке')
            return
          }
          if (isAlreadyBusySlot(item.category)) {
            this.$toast.warning('Этот слот уже занят, вытащи текущий предмет чтобы вставить другой')
            return
          }
          const inserted = await this.$store.dispatch('insertItem', item)
          if (!inserted) this.$toast.warning('Не удалось вставить модификацию: выбери доступный предмет')
        } else {
          this.$toast.warning('Сначала открой предмет для установки модификации')
        }
      }
    },
    confirmDeletion (item) {
      this.confirmModal = true
      this.confirmData = item
    },
    async del (item) {
      const deleted = await this.$store.dispatch('deleteItem', item)
      if (deleted) this.$toast.success(`${item.name} удалено`)
      else this.$toast.warning('Не удалось удалить предмет')
      this.clearData()
    },
    clearData () {
      this.confirmModal = false
      this.confirmData = {}
    },
    closeEnterKeyModal () {
      this.enterKeyModal = false
      this.enterKey = ''
    },
    closeEnterNameModal () {
      this.enterNameModal = false
      this.enterName = ''
    },
    async saveBuild () {
      if (this.saving) return
      const name = this.enterName.trim()
      if (!name) {
        this.$toast.warning('Введи имя билда')
        return
      }
      this.saving = true
      try {
        const form = {
          key: generateKey(),
          name,
          data: this.$store.state
        }

        await this.$store.dispatch('saveBuild', form)

        this.closeEnterNameModal()
        this.$toast.success('Успешно сохранено')
      } catch (e) {
        this.$toast.error(e.message)
      } finally {
        this.saving = false
      }
    },
    async loadBuild () {
      try {
        if (!this.enterKey.length) {
          this.$toast.warning('Ключ не может быть пустым')
          return
        }

        const response = await this.$store.dispatch('loadBuild', this.enterKey)

        this.closeEnterKeyModal()
        this.$toast.success(response)
      } catch (e) {
        this.enterKey = ''
        this.$toast.error(e.message)
      }
    },
    resetBuild () {
      this.$store.commit('resetBuild')
      this.$toast.success('Билд сброшен')
      getRandomVendorComment('onLoad')
    }
  }
}
</script>

<style lang="scss" scoped>
  @import "../styles/variables";
  @import "../styles/base";
  .inventory-main {
    h3 {
      text-align: center;
    }
    .inventory-scroll {
      width: 390px;
      height: 516px;
      .scrolly-bar.axis-y {
        width: 6px;
        border: 0;
        &:before {
          width: 100%;
          right: 0;
        }
      }
    }
    .inventory {
      display: flex;
      justify-content: center;
      flex-wrap: wrap;
      .cell {
        border: 1px solid #0c3a52;
        border-radius: 3px;
        margin: 3px;
        height: 35px;
        width: 35px;
      }
    }
    .balance {
      display: flex;
      justify-content: center;
      align-items: center;
      margin-top: 10px;
    }
    .helper-wrapper, .db {
      display: flex;
      justify-content: center;
    }
  }
</style>
