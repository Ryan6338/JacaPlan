const walkthroughLink = document.querySelector('.walkthrough-link');
const walkthrough = document.querySelector('.walkthrough-dialog');
const stillFrame = document.querySelector('.product-frame source');
const animationToggle = document.querySelector('.animation-toggle');
const reducedMotion = window.matchMedia(stillFrame.media);

function showStillFrame(stopped) {
  stillFrame.media = stopped ? 'all' : 'not all';
  animationToggle.textContent = stopped ? 'Play animation' : 'Stop animation';
}

showStillFrame(reducedMotion.matches);
animationToggle.hidden = false;
animationToggle.addEventListener('click', () => showStillFrame(stillFrame.media !== 'all'));
reducedMotion.addEventListener('change', event => showStillFrame(event.matches));

if (walkthrough && typeof walkthrough.showModal === 'function') {
  const media = walkthrough.querySelector('.walkthrough-media');

  walkthroughLink.addEventListener('click', (event) => {
    if (event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) return;

    event.preventDefault();
    const recording = new Image(1280, 688);
    recording.alt = 'JacaPlan screen recording of the Field Kit Launch schedule changing.';
    recording.src = walkthroughLink.href;
    media.replaceChildren(recording);
    walkthrough.showModal();
  });

  walkthrough.addEventListener('close', () => {
    media.replaceChildren();
    walkthroughLink.focus();
  });
}

const announcement = document.querySelector('#scenario-announcement');

document.querySelectorAll('.scenario-input').forEach((option) => {
  option.addEventListener('change', () => {
    announcement.textContent = option.id === 'delayed'
      ? 'Delayed plan. Release to field moves one day to Friday 16 January.'
      : 'Original plan. Release to field is Thursday 15 January.';
  });
});

const installers = document.querySelector('#installers');
const featured = document.querySelector('#featured-installer');
const otherInstallers = document.querySelector('#other-installers');
const downloadTitle = document.querySelector('.download-heading h3');
const heroDownload = document.querySelector('.hero .button-primary');

function desktopOS() {
  const { userAgentData, userAgent, platform, maxTouchPoints } = navigator;
  // Android and ChromeOS can report Linux. iPads can present as desktop Macs.
  if (userAgentData?.mobile || /Android|CrOS|iPhone|iPad|iPod|Mobile|Windows Phone/i.test(userAgent)) {
    return null;
  }

  const system = userAgentData?.platform || platform || userAgent;
  if (/^(Windows|Win32|Win64)$|Windows NT/i.test(system)) return 'Windows';
  if (/macOS|MacIntel|Macintosh|Mac OS X/i.test(system) && maxTouchPoints <= 1) return 'macOS';
  if (/\bLinux\b/i.test(system)) return 'Linux';
  return null;
}

async function processorArchitecture() {
  // MacIntel and Linux x86_64 are also reported on ARM machines.
  if (!navigator.userAgentData?.getHighEntropyValues) {
    return /\bLinux (aarch64|arm64)\b/i.test(navigator.platform) ? 'aarch64' : null;
  }

  try {
    const { architecture, bitness } = await navigator.userAgentData.getHighEntropyValues(
      ['architecture', 'bitness']
    );
    if (bitness !== '64') return null;
    if (architecture === 'arm') return 'aarch64';
    if (architecture === 'x86') return 'x86_64';
  } catch {
    // Browsers may decline to share processor details.
  }
  return null;
}

async function featureInstaller() {
  const os = desktopOS();
  const row = installers.querySelector(`[data-os="${os}"]`);
  if (!row) return;

  // Show the OS choices immediately, while processor and release details load.
  heroDownload.textContent = `Download for ${os}`;
  downloadTitle.replaceChildren('Download for ', ...row.querySelector('dt').childNodes);
  const links = [...row.querySelectorAll('a')];
  featured.append(...links);
  row.remove();
  featured.hidden = false;
  otherInstallers.hidden = false;

  if (os !== 'macOS' && os !== 'Linux') return;
  const architecture = await processorArchitecture();
  const note = document.createElement('p');
  const preferred = architecture && links.find(link => link.dataset.platform.includes(`-${architecture}.`));
  if (preferred && links.length === 2) {
    const other = links.find(link => link !== preferred);
    note.append('Other processor · ', other);
  } else if (os === 'macOS') {
    note.textContent = 'Check Apple menu → About This Mac. “Chip” means Apple silicon. “Processor” means Intel.';
  } else {
    const command = document.createElement('code');
    command.textContent = 'uname -m';
    note.append('Run ', command, ' in a terminal. Choose ARM64 for aarch64 or x86-64 for x86_64.');
  }
  featured.append(note);
}

async function updateDownloads() {
  const repository = 'Ryan6338/JacaPlan';
  const releases = `https://github.com/${repository}/releases`;
  let release;
  try {
    const response = await fetch(`https://api.github.com/repos/${repository}/releases/latest`, {
      credentials: 'omit',
      referrerPolicy: 'no-referrer',
      redirect: 'error',
    });
    if (!response.ok) return;
    release = await response.json();
  } catch {
    // The HTML links already point to GitHub's latest release page.
    return;
  }

  const tag = release?.tag_name;
  if (release?.draft !== false || release.prerelease !== false ||
      typeof tag !== 'string' || !/^v\d+\.\d+\.\d+$/.test(tag) || !Array.isArray(release.assets)) {
    return;
  }

  const version = document.querySelector('#latest-release');
  version.href = `${releases}/tag/${tag}`;
  version.textContent = tag;

  // Build links only to recognised files in this repository.
  const portable = document.querySelector('#portable');
  let missing = false;
  for (const link of document.querySelectorAll('a[data-platform]')) {
    const name = `jacaplan-${tag.slice(1)}-${link.dataset.platform}`;
    const uploaded = release.assets.some(asset =>
      asset?.name === name && asset.state === 'uploaded' && asset.size > 0
    );
    if (uploaded) {
      link.href = `${releases}/download/${tag}/${name}`;
    } else if (installers.contains(link) || featured.contains(link)) {
      link.hidden = true;
      missing = true;
    }
  }

  // Older releases only have portable downloads. Never label one as an installer.
  if (missing) {
    const note = document.querySelector('#installer-note');
    note.hidden = false;
    portable.open = true;
    installers.hidden = !installers.querySelector('a:not([hidden])');
    featured.hidden = !featured.querySelector('a:not([hidden])');
    otherInstallers.hidden = featured.hidden || installers.hidden;
    if (featured.hidden) {
      heroDownload.textContent = 'Download JacaPlan';
      downloadTitle.textContent = 'Installers';
    }
    if (featured.hidden && installers.hidden) {
      note.textContent = 'This release only offers portable downloads.';
    }
  }
}

function setupMacGuide() {
  const guide = document.querySelector('.mac-guide');
  const help = document.querySelector('.mac-help');
  const panels = [...guide.querySelectorAll('[data-clip]')];
  const fallback = guide.querySelector('.mac-fallback');
  const visual = guide.querySelector('.mac-visual');
  const progress = guide.querySelector('progress');
  const back = guide.querySelector('.mac-back');
  const next = guide.querySelector('.mac-next');
  const motion = guide.querySelector('.mac-motion');
  let steps;
  let index;
  let opener;
  let needsFile;
  let stopped = reducedMotion.matches;

  function showClip() {
    // Each file loops independently. Keep only the selected animation in the page.
    const image = new Image(814, 760);
    image.alt = ''; // The adjacent instructions describe the action.
    image.src = `assets/mac-guide/${steps[index].dataset.clip}${stopped ? '-still' : ''}.webp`;
    visual.replaceChildren(image);
    motion.textContent = stopped ? 'Play animation' : 'Stop animation';
  }

  function showStep(position) {
    index = position;
    panels.forEach(panel => { panel.hidden = panel !== steps[index]; });
    guide.querySelector('.mac-count').textContent = `Step ${index + 1} of ${steps.length}`;
    fallback.hidden = index !== 0 || !needsFile;
    progress.max = steps.length;
    progress.value = index + 1;
    back.disabled = index === 0;
    next.textContent = index === steps.length - 1 ? 'Done' : 'Next';
    showClip();
    guide.scrollTop = 0;
    if (guide.open && back.disabled) next.focus();
  }

  function openGuide(trigger, releasePage = false) {
    opener = trigger;
    needsFile = releasePage;
    const platform = opener.dataset.platform;
    const portable = Boolean(platform && !platform.endsWith('.pkg'));
    steps = panels.filter(panel => {
      if (panel.dataset.clip === 'warning') return panel.hasAttribute('data-portable') === portable;
      return !portable || panel.dataset.clip !== 'installer';
    });
    guide.querySelector('p[data-portable]').hidden = !portable;
    const file = releasePage ? opener.textContent : opener.pathname?.split('/').pop();
    guide.querySelector('.mac-filename').textContent = file || 'Installer guide';
    showStep(0);
    guide.showModal();
    guide.scrollTop = 0;
  }

  back.addEventListener('click', () => showStep(index - 1));
  next.addEventListener('click', () => {
    if (index === steps.length - 1) guide.close();
    else showStep(index + 1);
  });
  guide.querySelector('.mac-close').addEventListener('click', () => guide.close());
  guide.addEventListener('keydown', event => {
    if (event.metaKey || event.ctrlKey || event.altKey || event.shiftKey) return;
    if (event.key === 'ArrowLeft' && index > 0) showStep(index - 1);
    if (event.key === 'ArrowRight' && index + 1 < steps.length) showStep(index + 1);
  });
  motion.addEventListener('click', () => {
    stopped = !stopped;
    showClip();
  });
  reducedMotion.addEventListener('change', event => {
    stopped = event.matches;
    if (guide.open) showClip();
  });
  guide.addEventListener('close', () => {
    if (guide.open) return;
    visual.replaceChildren();
    opener.focus({ preventScroll: true });
  });
  help.hidden = false;
  help.addEventListener('click', () => openGuide(help));
  return openGuide;
}

const macDialog = document.querySelector('.mac-download-dialog');
if (typeof macDialog?.showModal === 'function') {
  const openGuide = setupMacGuide();
  const build = macDialog.querySelector('#mac-build span');
  let selected;

  function warnBeforeDownload(event) {
    if (event.type === 'auxclick' && event.button !== 1) return;
    event.preventDefault();
    selected = event.currentTarget;
    const portable = !selected.dataset.platform.endsWith('.pkg');
    build.textContent = `macOS · ${selected.textContent}${portable ? ' (portable)' : ''}`;
    macDialog.showModal();
  }

  for (const link of document.querySelectorAll('a[data-platform^="macos-"]')) {
    link.setAttribute('aria-haspopup', 'dialog');
    link.addEventListener('click', warnBeforeDownload);
    link.addEventListener('auxclick', warnBeforeDownload);
  }

  macDialog.querySelector('.button-primary').addEventListener('click', () => {
    // The latest release may have loaded while the visitor read the instructions.
    macDialog.close();
    const releasePage = selected.pathname.endsWith('/releases/latest');
    openGuide(selected, releasePage);
    // A release page would replace the guide. Attachments can use the current tab.
    if (releasePage) {
      window.open(selected.href, '_blank', 'noopener');
    } else {
      window.location.assign(selected.href);
    }
  });
}

featureInstaller();
updateDownloads();
