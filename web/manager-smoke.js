async ([encoded, modes]) => {
  const {local,latest} = await import('./catalog.js')
  const {state, mount} = await import('./storage.js')
  const plugin = 'shinki.emu.cmvs'
  console.log(JSON.stringify(await latest({url:local})))
  await window.shinki('refresh')
  await window.shinki('install', JSON.stringify([plugin, local]))
  const core = new Map(await state('cores-v4-layout2')).get(plugin)
  if (!core || core.source !== local) throw Error('Local ZIP installation failed '+document.body.innerText.slice(-600))
  const results = [['installed', core.entry.sha256]]
  console.log('installed ' + core.entry.sha256)
  const game = {id: 'cmvs-native-save'}
  const sleep = n => new Promise(resolve => setTimeout(resolve, n))
  for (const mode of modes) {
    const paths = ['start.ps3','cmvs.cfg','red.pb3','blu.pb3','voice.wav','sample.mgv']
    const files = paths.map(path => new File([Uint8Array.from(atob(encoded[path === 'start.ps3' ? mode+'.ps3' : path]), c=>c.charCodeAt(0))],path))
    const storage = await mount(game, [], ['save/'])
    const worker = new Worker('./worker.js', {type:'module'})
    const canvas = new OffscreenCanvas(160,96)
    const {port1,port2} = new MessageChannel()
    let error, writes = Promise.resolve(), peak = 0, played = 0
    const events = [], pixels = [], colors=[]
    const wait = async type => {
      for (let n=0;n<400;n++) {
        if (error) throw Error(mode + ': ' + error)
        const i = events.findIndex(d=>d.type === type)
        if (i !== -1) return events.splice(i,1)[0]
        await sleep(25)
      }
      throw Error(mode + ' timeout waiting for ' + type)
    }
    worker.onmessage = ({data}) => {
      if (data.type === 'error') error = data.message
      else if (data.type === 'persist') writes = writes.then(()=>storage.persist(data.path,data.bytes))
      else events.push(data)
    }
    worker.onerror = e => {error = e.message || 'Worker failed'}
    port1.onmessage = ({data}) => {
      if (!(data.chunk instanceof Float32Array) || !data.chunk.every(Number.isFinite)) {
        error = 'invalid PCM'
        return
      }
      peak = Math.max(peak,...data.chunk.map(Math.abs))
      played += data.frames
      port1.postMessage({type:'played',epoch:data.epoch,played})
    }
    try {
      worker.postMessage({...core,type:'start',canvas,width:160,height:96,display:{period:0,passes:[]},
        files,paths,saves:storage.saves,audioPort:port2,sampleRate:48000},[canvas,port2])
      await wait('started')
      const timer = setInterval(()=>port1.postMessage(480),10)
      try {
        for (let i=0;i<(mode==='movie'?8:2);i++) {
          await sleep(130)
          worker.postMessage({type:'menu'})
          const {data,width,height} = await wait('menu')
          const offset=(Math.floor(height/2)*width+Math.floor(width/2))*4
          pixels.push([...data.slice(offset,offset+4)])
          colors.push(new Set(new Uint32Array(data.buffer)).size)
          worker.postMessage({type:'pause',mask:0})
          if (!i && mode!=='movie') for (const kind of [2,3,4,5])
            worker.postMessage({type:'input',kind,code:kind>3?13:0,x:80,y:48})
        }
      } finally {clearInterval(timer)}
      worker.postMessage({type:'close'})
      await wait('closed')
      await writes
      const saves=(await mount(game,[],['save/'])).saves
      const slot=new Map(saves).get('save/save987.dat')
      const result={mode,pixels,colors,peak,played,slot:slot?.length,magic:slot && String.fromCharCode(...slot.slice(0,4))}
      console.log(JSON.stringify(result))
      results.push(result)
      if (mode==='scene' && pixels[0][0]<180) throw Error('PB3 frame missing')
      if (['audio','movie'].includes(mode) && (!played || peak<0.001)) throw Error('No audible samples')
      if (mode==='movie' && new Set(pixels.map(String)).size<2) throw Error('No movie frames')
      if (mode==='text' && Math.max(...colors)<4) throw Error('No antialiased text')
      if (mode==='restore' && (result.magic!=='CSV2' || pixels[0][2]!==240 || pixels[1][0]!==240))
        throw Error('Input did not restore saved red scene from blue')
      if (mode==='save' && result.magic!=='CSV2') throw Error('Native slot missing')
    } finally {worker.terminate(); port1.close()}
  }
  if (!modes.includes('audio')) return results
  // Exercise the browser player as well as the raw Worker message checks.
  const {play, sessionAction} = await import('./player.js')
  const storage = await mount(game, [], ['save/'])
  const paths = ['start.ps3','cmvs.cfg','red.pb3','blu.pb3','voice.wav']
  const files = paths.map(path => new File([Uint8Array.from(atob(encoded[path === 'start.ps3' ? 'audio.ps3' : path]), c=>c.charCodeAt(0))],path))
  // Passive tap on the real Manager worklet, without changing its destination or clock.
  const Worklet = window.AudioWorkletNode
  let analyser
  window.AudioWorkletNode = class extends Worklet {
    constructor(...args) {
      super(...args)
      analyser = this.context.createAnalyser()
      this.connect(analyser)
    }
  }
  try {
    for (let run = 0; run < 2; run++) {
      let level = 0
      const events = []
      await play(core, files.map((file,i) => ({file,path:paths[i]})), storage, null, {silent: false}, event => {
        events.push(event)
        if (event === 'started') {
          const canvas = document.getElementById('screen')
          for (const type of ['keydown', 'keyup'])
            canvas.dispatchEvent(new KeyboardEvent(type, {key: 'Enter', code: 'Enter', keyCode: 13, bubbles: true}))
          let remaining = 80
          const samples = new Float32Array(2048)
          const timer = setInterval(() => {
            analyser?.getFloatTimeDomainData(samples)
            level = Math.max(level, ...samples.map(Math.abs))
            if (level > 0.001 || !--remaining) {
              clearInterval(timer)
              sessionAction('leave')
            }
          }, 25)
        }
      })
      if (events.join() !== 'started,closed') throw Error('Player lifecycle ' + events)
      if (level < 0.001) throw Error('Manager player worklet silent')
      results.push(['player', ...events, level])
    }
  } finally { window.AudioWorkletNode = Worklet }
  return results
}
