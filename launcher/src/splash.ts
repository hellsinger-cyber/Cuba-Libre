/** Cuba Libre's opening title. Only the launcher draws this scene. */
let cut: (() => void) | null = null
let played = false

export function playSignatureSplash(host: HTMLElement, logo: string, coast: string): void {
  if (!played) show(host, logo, coast)
}

export function replaySignatureSplash(host: HTMLElement, logo: string, coast: string): void {
  cut?.()
  show(host, logo, coast)
}

function show(host: HTMLElement, logo: string, coast: string): void {
  const root = document.documentElement
  if (root.dataset.gameRunning === 'true' || document.hidden) return
  played = true
  const still = matchMedia('(prefers-reduced-motion: reduce)').matches
  const panel = document.createElement('div')
  panel.className = 'isla-opening'
  panel.setAttribute('role', 'presentation')
  panel.innerHTML = `
    <div class="isla-horizon" aria-hidden="true"></div>
    <div class="isla-shade"></div>
    <div class="isla-lockup" data-no-i18n>
      <div class="isla-sign"><img alt="Cuba Libre" draggable="false"><div class="isla-sheen"></div></div>
      <div class="isla-edition">v1.5.0 · Water &amp; Reflection Fidelity</div>
    </div>
    <div class="isla-skip">Click anywhere to skip</div>`
  panel.querySelector('img')!.src = logo
  panel.querySelector<HTMLElement>('.isla-horizon')!.style.backgroundImage = 'url("' + coast + '")'
  panel.querySelector<HTMLElement>('.isla-sheen')!.style.maskImage = 'url("' + logo + '")'

  let timer = 0
  let leaving = false
  const watch = new MutationObserver(() => {
    if (root.dataset.gameRunning === 'true') remove()
  })
  function hidden(): void { if (document.hidden) remove() }
  function key(e: KeyboardEvent): void {
    if (['Shift', 'Control', 'Alt', 'AltGraph', 'Meta'].includes(e.key)) return
    if (!e.ctrlKey && !e.altKey && !e.metaKey) e.preventDefault()
    e.stopImmediatePropagation()
    dismiss()
  }
  function remove(): void {
    clearTimeout(timer)
    watch.disconnect()
    window.removeEventListener('keydown', key, true)
    document.removeEventListener('visibilitychange', hidden)
    panel.removeEventListener('pointerdown', dismiss)
    panel.remove()
    if (cut === remove) cut = null
  }
  function dismiss(): void {
    if (leaving) return remove()
    leaving = true
    clearTimeout(timer)
    panel.classList.add('is-leaving')
    timer = window.setTimeout(remove, 165)
  }
  function land(): void {
    if (still) return dismiss()
    const target = host.querySelector<HTMLElement>('.teq-hero-logo')
    const rect = target?.getBoundingClientRect()
    if (!rect || rect.width < 5 || rect.top < 0 || rect.bottom > innerHeight) return dismiss()
    const sign = panel.querySelector<HTMLElement>('.isla-sign')!
    const area = sign.getBoundingClientRect()
    if (area.width < 5) return dismiss()
    const dx = rect.x - area.x, dy = rect.y - area.y
    const ratio = rect.width / area.width
    leaving = true
    panel.classList.add('is-landing')
    sign.animate([{ transform: 'none' }, { transform: 'translate(' + dx + 'px,' + dy + 'px) scale(' + ratio + ')' }],
      { duration: 540, easing: 'cubic-bezier(.68,.02,.17,1)', fill: 'forwards' })
    timer = window.setTimeout(remove, 555)
  }
  window.addEventListener('keydown', key, true)
  document.addEventListener('visibilitychange', hidden)
  panel.addEventListener('pointerdown', dismiss)
  watch.observe(root, { attributes: true, attributeFilter: ['data-game-running'] })
  cut = remove
  host.appendChild(panel)
  timer = window.setTimeout(land, still ? 950 : 2050)
}
