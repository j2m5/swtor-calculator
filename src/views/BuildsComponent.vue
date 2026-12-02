<template>
  <div class="builds">
    <the-navigation />
    <scrolly v-if="builds.length" class="scrollbar" :parentScroll="false">
      <scrolly-viewport>
        <div class="scrollable-table">
          <table>
            <tr>
              <th>Имя</th>
              <th>Ключ</th>
              <th>Действия</th>
            </tr>
            <tr v-for="build in builds" :key="build.id">
              <td>{{ build.name }}</td>
              <td>{{ build.key }}</td>
              <td>
                <div class="actions">
                  <button type="button" class="link" @click="loadBuild(build.key)">[Загрузить]</button>
                  <button type="button" class="link" @click="confirmDeletion(build.key)">[Удалить]</button>
                </div>
              </td>
            </tr>
          </table>
        </div>
      </scrolly-viewport>
      <scrolly-bar axis="y" />
    </scrolly>
    <div v-else class="empty">Нет сохраненных билдов</div>
    <confirm-modal
      :visible="confirmDeletionModal"
      action-text="Удалить билд?"
      confirm-btn-text="Удалить"
      reject-btn-text="Отменить"
      @confirm="deleteBuild(confirmData)"
      @reject="clear"
    />
  </div>
</template>

<script>
import { db } from '@/database'
import { Scrolly, ScrollyViewport, ScrollyBar } from 'vue-scrolly'
const TheNavigation = () => import('@/components/generic/TheNavigation')
const ConfirmModal = () => import('@/components/specific/ConfirmModal')
export default {
  name: 'BuildsComponent',
  components: { Scrolly, ScrollyViewport, ScrollyBar, TheNavigation, ConfirmModal },
  data () {
    return {
      confirmDeletionModal: false,
      confirmData: null,
      builds: []
    }
  },
  created () {
    this.getBuilds()
  },
  methods: {
    confirmDeletion (key) {
      this.confirmDeletionModal = true
      this.confirmData = key
    },
    clear () {
      this.confirmDeletionModal = false
      this.confirmData = null
    },
    async getBuilds () {
      try {
        this.builds = await db.builds.toArray()
      } catch (e) {
        this.$toast.warning(e)
      }
    },
    async loadBuild (key) {
      try {
        const response = await this.$store.dispatch('loadBuild', key)
        await this.$router.push({ name: 'Main' })
        this.$toast.success(response)
      } catch (e) {
        this.$toast.error(e.message)
      }
    },
    async deleteBuild (key) {
      try {
        const response = await this.$store.dispatch('deleteBuild', key)
        await this.getBuilds()
        this.$toast.success(response)
        this.clear()
      } catch (e) {
        this.$toast.error(e.message)
      }
    }
  }
}
</script>

<style lang="scss" scoped>
  .builds {
    width: 800px;
  }
  .scrollbar {
    height: 700px;
    .scrolly-bar:before {
      background: #0e3662;
      width: 30%;
      right: -15px;
    }
  }
  .scrollable-table {
    margin-top: 15px;
    border: 1px solid #444444;
    table {
      width: 100%;
      table-layout: fixed;
      border-collapse: collapse;
    }
    th, td {
      border: 1px solid #444444;
      padding: 5px 14px;
      text-align: left;
      overflow-wrap: anywhere;
    }
    th {
      background-color: #0e3662;
    }
    .actions {
      display: flex;
      flex-wrap: wrap;
      gap: 4px;
      .link {
        color: #fdd31c;
        background: none;
        border: 0;
        padding: 0;
        font: inherit;
      }
    }
  }
</style>
