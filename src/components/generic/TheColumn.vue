<template>
  <GChart type="ColumnChart" :data="data" :options="options" />
</template>

<script>
import { GChart } from 'vue-google-charts/legacy'
export default {
  name: 'TheColumn',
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
          left: 40,
          height: '66%',
          width: '84%'
        },
        hAxis: {
          baselineColor: '#d4d1cb',
          gridlines: {
            color: '#d4d1cb'
          },
          minorGridlines: {
            color: '#d4d1cb'
          },
          textStyle: {
            color: '#d4d1cb'
          }
        },
        vAxis: {
          gridlines: {
            color: '#d4d1cb'
          },
          textStyle: {
            color: '#d4d1cb'
          }
        },
        legend: {
          position: 'top',
          maxLines: 3,
          alignment: 'center',
          textStyle: {
            fontSize: 11,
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
