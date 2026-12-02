import rakata from '@/data/equipment/rakata'
import disciplines from '@/data/disciplines'
import augments from '@/data/equipment/augments'
import ears from '@/data/equipment/ears'
import stims from '@/data/stims'
import { generateKey } from '@/helpers/index'
import legendaries from '@/data/equipment/legendaries'
import implants from '@/data/implants'
import relics from '@/data/equipment/relics'
import { GoogleGenAI } from '@google/genai'

class AlfeAI {
  constructor () {
    this.response = null
    this.history = []
    this.ai = new GoogleGenAI({
      apiKey: 'AIzaSyAgfmJHKLbd3FLsSjiZmak0N_2fNSUK3XA'
    })
  }

  async getResponse(input) {
    const prompt = this.generatePrompt(input)

    const { text } = await this.ai.models.generateContent({
      model: 'gemini-2.5-flash',
      contents: prompt
    })

    this.response = text

    console.log(this.response)
  }

  generatePrompt(input) {
    const [swtorClass, swtorDiscipline, swtorAugmentRating] = input

    const promptParts = [
      'Ты опытный игрок в Star Wars The Old Republic и теорикрафтер хорошо разбирающийся в Best in Slot (BiS) экипировке',
      'Твоя задача собрать комплект экипировки для',
      `класса ${swtorClass} и дисциплины ${swtorDiscipline}, с использованием аугментов рейтинга ${swtorAugmentRating}`,
      'Важно: экипировка любого персонажа игры состоит из 14 предметов',
      'Эти предметы: Helmet, Chest, Gloves, Legs, Boots, Wrist, Waist, Mainhand (оружие правой руки), Offhand (оружие левой руки)',
      'Ear, Implant (доступно в 2 слота), Relic (доступно в 2 слота)',
      'Аугмент (Augment), дополнительный предмет с характеристиками который может быть вставлен в любой вышеперечисленный предмет и усиливающий его характеристики',
      'аугмент можно вставить в любой предмет экипировки, то есть максимум 14 аугментов может быть использовано для усиления комплекта экипировки',
      `используй этот массив дисциплин ${JSON.stringify(disciplines)} как карту, он содержит в себе всю необходимую информацию для подбора элементов экипировки для выбранного класса и дисциплины`,
      'поле statsRequirement содержит ключи характеристик которые нужно собрать, значение ключей сумма характеристики которая должна быть собрана экипировкой',
      'основные целевые характеристики которые нужно собирать - Accuracy, Alacrity, Shield, все остальные собираются по остаточному принципу',
      'постарайся собрать экипировку таким образом чтобы минимизировать оверкап характеристики, например: требуемое количество Accuracy = 2694, едва ли получится собрать ровно столько но чем ближе к 2694 тем лучше',
      'аналогично с остальными целевыми характеристиками',
      'отдельного внимания заслуживает характеристика Accuracy, помимо предметов экипировки и аугментов, небольшое количество Accuracy можно получить используя стим',
      `стим это временный бафф который можно продлевать постоянно использовав специальный предмет, данные по стимам здесь ${JSON.stringify(stims)}`,
      `также внимания требуют предметы типа Relic, они имеют 2 слота, и все данные по ним здесь ${JSON.stringify(relics)}`,
      'но для дисциплин с ролью DPS и HEAL мы просто берем два конкретных релика: Rakata Relic of Focused Retribution и Rakata Relic of Serendipitous Assault',
      'для роли TANK мы можем использовать эти два Relic-предмета: Rakata Relic of the Shield Matrix и Rakata Relic of Avoidance, можно использовать два одинаковых для сборки целевой суммы Shield если нужно (главное избежать сильного оверкапа!)',
      'также внимание требуют предметы типа Implant, но они используются для сборки целевых сумм характеристик лишь косвенно, поскольку для каждой дисциплины уже определены импланты с оптимальными эффектами',
      'а сами импланты представлены только одной версией, например имплант Gathering Storm Package содержит только Alacrity, нет его версии с Accuracy или Critical или с другой характеристикой',
      `просто бери как есть оба импланта взяв из соответствующего объекта дисциплины в массиве disciplines поле implants, информация по названиям и ключевой характеристике предмета здесь ${JSON.stringify(implants)}, информация о характеристиках имплантов здесь ${JSON.stringify(legendaries)}`,
      'тебе нужно сопоставить оба массива и вернуть в ответе два импланта из массива legendaries соответствующие характеристикам из массива implants',
      `здесь основной массив данных по предметам экипировки ${JSON.stringify(rakata)} и ${JSON.stringify(ears)} смотри поле statmodifiers и в ней ищи целевую характеристику прежде чем принять решение добавлять его в результирующую выборку или нет`,
      `здесь массив аугментов ${JSON.stringify(augments)} по структуре такой же как и rakata, но обрати внимание на поле rating, его значение должно соответствовать ${swtorAugmentRating}`,
      'верни ответ с собранной экипировкой в виде массива вида string[] где каждый элемент массива это имя предмета, также верни какой целевой характеристики сколько получилось в результате сборки экипировки'
    ]

    return promptParts.join(',')
  }

  addMessage(message) {
    this.history.push({
      id: generateKey(32),
      response: message
    })
  }

  clearHistory () {
    this.history.splice(1, this.history.length - 1)
  }
}

export { AlfeAI }
