// The now / later / cancel question, as a window.
//
// Firefox's notifications have no buttons, so the three answers cannot live in
// one. This page is the same question with the same three outs, and it works in
// every browser, which also makes the two builds behave the same way.
const params = new URLSearchParams(location.search);
const id = params.get('id') || '';
const label = params.get('label') || 'this file';
document.getElementById('what').textContent = label;

function answer(choice) {
  chrome.runtime.sendMessage({ type: 'answer-download', id, choice }, () => {
    window.close();
  });
}

document.getElementById('now').addEventListener('click', () => answer('now'));
document.getElementById('later').addEventListener('click', () => answer('later'));
document.getElementById('cancel').addEventListener('click', () => answer('cancel'));
window.addEventListener('keydown', (event) => {
  if (event.key === 'Escape') answer('later');
});
