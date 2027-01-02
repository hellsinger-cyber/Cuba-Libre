import { invoke } from '@tauri-apps/api/core'
import { getCurrentWindow } from '@tauri-apps/api/window'
import logo from './assets/cuba-libre.png'
import './runtime-terms.css'

type Review = {
  documents: { title: string; text: string }[]
  agreement: string
  revision: string
}

export async function reviewRuntimeTerms(root: HTMLElement): Promise<boolean> {
  const request = (acceptedRevision: string | null) =>
    invoke<Review | null>('runtime_terms', { acceptedRevision })

  let review: Review | null = null
  let failure: string | undefined
  try {
    review = await request(null)
    if (review === null) return true
  } catch (error) {
    failure = String(error)
  }

  root.innerHTML = `
    <div class="runtime-screen">
      <section class="runtime-panel" role="dialog" aria-modal="true" aria-labelledby="runtime-title">
        <header data-tauri-drag-region>
          <img alt="Cuba Libre" draggable="false">
          <button type="button" class="runtime-close" aria-label="Close Cuba Libre">×</button>
        </header>
        <h1 id="runtime-title">Microsoft runtime terms</h1>
        <p class="runtime-intro">Review the licenses for the Microsoft components included in this Windows package.
          Your choice is saved locally for this Windows account.</p>
        <div class="runtime-options" role="group" aria-label="License documents"></div>
        <div class="runtime-text" tabindex="0" role="region"></div>
        <label><input type="checkbox" autocomplete="off"><span></span></label>
        <p class="runtime-error" role="alert" hidden></p>
        <footer>
          <button class="runtime-decline" type="button">Decline &amp; Exit</button>
          <button class="runtime-agree" type="button" disabled>I Agree</button>
        </footer>
      </section>
    </div>`

  const panel = root.querySelector<HTMLElement>('.runtime-panel')!
  panel.querySelector('img')!.src = logo
  const exit = panel.querySelector<HTMLButtonElement>('.runtime-decline')!
  const close = panel.querySelector<HTMLButtonElement>('.runtime-close')!
  const agree = panel.querySelector<HTMLButtonElement>('.runtime-agree')!
  const check = panel.querySelector('input')!
  const alert = panel.querySelector<HTMLElement>('.runtime-error')!
  const showError = (reason: unknown) => {
    alert.textContent = String(reason)
    alert.hidden = false
  }

  let pending = false
  const quit = () => {
    if (!pending) void getCurrentWindow().close().catch(showError)
  }
  exit.onclick = quit
  close.onclick = quit
  panel.onkeydown = event => {
    if (event.key === 'Escape') quit()
  }
  if (!review) {
    panel.classList.add('runtime-blocked')
    panel.querySelector('h1')!.textContent = 'Unable to open Cuba Libre'
    exit.textContent = 'Exit'
    showError(failure || 'Please check the extracted Windows package.')
    exit.focus()
    return false
  }

  const { documents, revision, agreement } = review
  const options = panel.querySelector<HTMLElement>('.runtime-options')!
  const body = panel.querySelector<HTMLElement>('.runtime-text')!
  const buttons = documents.map(({ title, text }) => {
    const button = document.createElement('button')
    button.type = 'button'
    button.textContent = title
    button.onclick = () => {
      for (const other of buttons) other.setAttribute('aria-pressed', String(other === button))
      body.setAttribute('aria-label', title + ' license')
      body.textContent = text
      body.scrollTop = 0
    }
    options.append(button)
    return button
  })
  buttons[0].click()
  buttons[0].focus()
  panel.querySelector('label span')!.textContent = agreement
  check.checked = false
  check.onchange = () => { agree.disabled = pending || !check.checked }

  return new Promise<boolean>(resolve => {
    agree.onclick = async () => {
      if (!check.checked || pending) return
      pending = true
      check.disabled = agree.disabled = exit.disabled = close.disabled = true
      try {
        if (await request(revision) !== null) throw new Error('Please reopen Cuba Libre to review the current terms.')
        root.replaceChildren()
        resolve(true)
      } catch (error) {
        pending = false
        check.disabled = exit.disabled = close.disabled = false
        check.checked = false
        showError(error)
        check.focus()
      }
    }
  })
}
