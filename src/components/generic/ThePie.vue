<template>
  <GChart type="PieChart" :data="data" :options="options" />
</template>

<script>
import { GChart } from 'vue-google-charts/legacy'
export default {
  name: 'ThePie',
  components: { GChart },
  props: {
    data: {
      type: Array,
      required: true
    }
  },
  data () {
    return {
      options: {
        backgroundColor: 'transparent',
        chartArea: {
          height: '88%',
          width: '83%'
        },
        legend: {
          alignment: 'center',
          textStyle: {
            color: '#d4d1cb'
          }
        }
      }
    }
  }
}
</script>

<style scoped>

</style>
