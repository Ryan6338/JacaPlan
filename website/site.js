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
  const installers = document.querySelector('#installers');
  const portable = document.querySelector('#portable');
  let missing = 0;
  for (const link of document.querySelectorAll('a[data-platform]')) {
    const name = `jacaplan-${tag.slice(1)}-${link.dataset.platform}`;
    const uploaded = release.assets.some(asset =>
      asset?.name === name && asset.state === 'uploaded' && asset.size > 0
    );
    if (uploaded) {
      link.href = `${releases}/download/${tag}/${name}`;
    } else if (installers.contains(link)) {
      link.hidden = true;
      missing++;
    }
  }

  // Older releases only have portable downloads. Never label one as an installer.
  if (missing) {
    const note = document.querySelector('#installer-note');
    note.hidden = false;
    portable.open = true;
    if (missing === installers.querySelectorAll('a').length) {
      installers.hidden = true;
      note.textContent = 'This release only offers portable downloads.';
    }
  }
}

updateDownloads();
