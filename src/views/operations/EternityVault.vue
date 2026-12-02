<template>
  <div class="ev-wrapper">
    <div class="preview">
      <div class="current-row">
        <h1 v-if="currentRow >= 0">{{ currentRow + 1 }}</h1>
        <div v-if="currentRow >= 0">Текущий ряд</div>
        <div v-else>Пилон собран</div>
      </div>
      <div class="matrix-wrapper">
        <div class="matrix">
          <div v-for="(item, index) in preview" :key="index" class="matrix-item">
            <img v-if="item" :src="require(`../../assets/ev-${item}.png`)" alt="">
          </div>
        </div>
      </div>
    </div>
    <div class="pylon">
      <div class="pylon-columns">
        <div v-if="mode === 'calibration'" class="pylon-calibration-col">
          <div v-for="(item, index) in pylon.firstCol" :key="index">
            <the-button :disabled="commits[index]" btn-text="Влево (Л/П)" @btn-click="calibrate('left', index)" />
            <the-button :disabled="commits[index]" btn-text="Влево (Центр)" @btn-click="calibrateCenter('left', index)" />
          </div>
        </div>
        <div v-else class="pylon-calibration-col">
          <div v-for="(item, index) in stepsForEachRow" :key="index" style="display: flex; justify-content: center;">
            <span>{{ item.leftStepsCount }} раз(а)</span>
          </div>
        </div>
        <div class="pylon-col">
          <div v-for="(color, key) in pylon.firstCol" :key="key + 10">
            <img :src="require(`../../assets/${getColorImageName(color)}`)" alt="">
          </div>
        </div>
        <div class="pylon-col">
          <div v-for="(color, key) in pylon.secondCol" :key="key + 20">
            <img :src="require(`../../assets/${getColorImageName(color)}`)" alt="">
          </div>
        </div>
        <div class="pylon-col">
          <div v-for="(color, key) in pylon.thirdCol" :key="key + 30">
            <img :src="require(`../../assets/${getColorImageName(color)}`)" alt="">
          </div>
        </div>
        <div v-if="mode === 'calibration'" class="pylon-calibration-col">
          <div v-for="(item, index) in pylon.firstCol" :key="index">
            <the-button :disabled="commits[index]" btn-text="Вправо (Л/П)" @btn-click="calibrate('right', index)" />
            <the-button :disabled="commits[index]" btn-text="Вправо (Центр)" @btn-click="calibrateCenter('right', index)" />
          </div>
        </div>
        <div v-else class="pylon-calibration-col">
          <div v-for="(item, index) in stepsForEachRow" :key="index" style="display: flex; justify-content: center;">
            <span>{{ item.rightStepsCount }} раз(а)</span>
          </div>
        </div>
      </div>
      <div class="pylon-buttons">
        <div class="row">
          <div class="mode">
            <the-button btn-text="Режим калибровки пилона" @btn-click="setMode('calibration')" />
          </div>
          <div class="mode">
            <the-button btn-text="Режим вращения пилона" @btn-click="setMode('rotation')" />
          </div>
        </div>
      </div>
      <div v-if="mode === 'rotation' && currentRow >= 0" class="pylon-buttons">
        <div class="row">
          <the-button btn-text="Влево" @btn-click="rotate('left')" />
          <the-button btn-text="Фиксация" @btn-click="commit" />
          <the-button btn-text="Вправо" @btn-click="rotate('right')" />
        </div>
        <div v-if="steps" class="rotation-info">
          <div>Для сборки текущего ряда нужно повернуть пилон:</div>
          <div>{{ steps.leftStepsCount }} раз(а) влево, или</div>
          <div>{{ steps.rightStepsCount }} раз(а) вправо</div>
        </div>
      </div>
      <div class="pylon-buttons">
        <div class="row">
          <the-button btn-text="Сброс" @btn-click="reset" />
        </div>
      </div>
    </div>
  </div>
</template>

<script>
const TheButton = () => import('@/components/generic/TheButton')
export default {
  name: 'EternityVault',
  components: { TheButton },
  data () {
    return {
      mode: 'calibration',
      pylon: {},
      colors: ['red', 'purple', 'white', 'yellow', 'blue', 'green'],
      commits: [false, false, false, false],
      currentRow: 3
    }
  },
  computed: {
    steps () {
      if (this.currentRow < 0) return null

      const { current } = this.getMetadata(this.pylon.secondCol)
      const target = this.colors.indexOf(this.pylon.firstCol[this.currentRow])

      const total = this.colors.length

      const leftStepsCount = (current - target + total) % total
      const rightStepsCount = (target - current + total) % total

      return { leftStepsCount, rightStepsCount }
    },
    stepsForEachRow () {
      const result = []

      for (let i = 0; i < 4; i++) {
        const { current } = this.getMetadata(this.pylon.secondCol, i)
        const target = this.colors.indexOf(this.pylon.firstCol[i])

        const total = this.colors.length

        const leftStepsCount = (current - target + total) % total
        const rightStepsCount = (target - current + total) % total

        result.push({ leftStepsCount, rightStepsCount })
      }

      return result
    },
    preview () {
      const indexes = [2, 5, 9, 15, 19, 22].reverse()
      const preview = Array(25).fill(null)

      indexes.forEach((el, index) => {
        preview[el] = this.colors[index]
      })

      return preview
    }
  },
  created () {
    this.getPylon()
  },
  methods: {
    rotate (to) {
      if (!this.validate(['left', 'right'], to)) return
      if (this.currentRow < 0 || this.commits[this.currentRow]) return

      const { next, previous } = this.getMetadata(this.pylon.secondCol)

      if (to === 'left') {
        this.pylon.secondCol.splice(this.currentRow, 1, this.colors[previous])
      } else {
        this.pylon.secondCol.splice(this.currentRow, 1, this.colors[next])
      }
    },
    calibrate (to, row) {
      if (!this.validate(['left', 'right'], to)) return
      if (this.commits[row]) return

      const { next, previous } = this.getMetadata(this.pylon.firstCol, row)

      if (to === 'left') {
        this.pylon.firstCol.splice(row, 1, this.colors[previous])
        this.pylon.thirdCol.splice(row, 1, this.colors[previous])
      } else {
        this.pylon.firstCol.splice(row, 1, this.colors[next])
        this.pylon.thirdCol.splice(row, 1, this.colors[next])
      }
    },
    calibrateCenter (to, row) {
      if (!this.validate(['left', 'right'], to)) return
      if (this.commits[row]) return

      const { next, previous } = this.getMetadata(this.pylon.secondCol, row)

      if (to === 'left') {
        this.pylon.secondCol.splice(row, 1, this.colors[previous])
      } else {
        this.pylon.secondCol.splice(row, 1, this.colors[next])
      }
    },
    commit () {
      if (this.currentRow < 0) {
        this.$toast.warning('Фиксация невозможна')
        return
      }

      if (!this.checkRow()) {
        this.$toast.warning('Все цвета должны совпадать')
        return
      }

      this.commits.splice(this.currentRow, 1, true)
      this.currentRow--
      this.$toast.success('Фиксация ряда')
    },
    reset () {
      this.commits = [false, false, false, false]
      this.currentRow = 3

      this.getPylon()
    },
    getPylon () {
      const firstCol = this.getRandomColors()
      const secondCol = this.getRandomColors()
      const thirdCol = [...firstCol]

      this.pylon = { firstCol, secondCol, thirdCol }
    },
    setMode (mode) {
      if (!this.validate(['calibration', 'rotation'], mode)) return

      this.mode = mode
    },
    getMetadata (column, row = null) {
      const current = row !== null ? this.colors.indexOf(column[row]) : this.colors.indexOf(column[this.currentRow])
      const next = current !== this.colors.length - 1 ? current + 1 : 0
      const previous = current !== 0 ? current - 1 : this.colors.length - 1

      return { current, next, previous }
    },
    getRandomColors () {
      const shuffled = [...this.colors]

      for (let i = shuffled.length - 1; i > 0; i--) {
        const j = Math.floor(Math.random() * (i + 1))

        ;([shuffled[i], shuffled[j]] = [shuffled[j], shuffled[i]])
      }

      return shuffled.slice(0, Math.min(4, shuffled.length))
    },
    getColorImageName (color) {
      return `ev-${color}.png`
    },
    validate (array, input) {
      return !!array.includes(input)
    },
    checkRow () {
      const row = [
        this.pylon.firstCol[this.currentRow],
        this.pylon.secondCol[this.currentRow],
        this.pylon.thirdCol[this.currentRow]
      ]

      return !!row.every((color) => color === row[0])
    }
  }
}
</script>

<style lang="scss" scoped>
  .ev-wrapper {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-start;
    justify-content: space-around;
    gap: 16px;
    margin-top: 10px;
    .preview {
      position: relative;
      width: 440px;
      max-width: 100%;
      background: url("../../assets/hexagon.png") no-repeat center 45% / 100% auto;
      .current-row {
        position: absolute;
        left: 50%;
        top: 50%;
        transform: translate(-50%, -50%);
        text-align: center;
        h1 {
          font-size: 75px;
          margin: 0;
        }
        div {
          font-size: 14px;
        }
      }
      .matrix {
        display: grid;
        grid-template-columns: repeat(5, minmax(0, 1fr));
        .matrix-item {
          aspect-ratio: 1;
          img {
            display: block;
            width: 100%;
            height: 100%;
          }
        }
      }
    }
    .pylon {
      width: 574px;
      max-width: 100%;
      .pylon-columns {
        display: grid;
        grid-template-columns: minmax(0, 1.4fr) repeat(3, minmax(0, 1fr)) minmax(0, 1.4fr);
        gap: 10px;
      }
      .pylon-col, .pylon-calibration-col {
        display: grid;
        grid-template-rows: repeat(4, 1fr);
        align-items: center;
        text-align: center;
      }
      .pylon-col img {
        display: block;
        width: 100%;
        max-width: 88px;
        margin: auto;
      }
      .pylon-calibration-col {
        button {
          display: block;
          max-width: 100%;
          margin: 4px auto;
          padding: 4px;
          &:disabled {
            cursor: not-allowed;
            opacity: 0.5;
          }
        }
      }
      .pylon-buttons {
        .row {
          display: flex;
          flex-wrap: wrap;
          row-gap: 6px;
          justify-content: center;
          margin-top: 20px;
        }
        .rotation-info {
          margin-top: 10px;
          text-align: center;
        }
      }
    }
  }
</style>
