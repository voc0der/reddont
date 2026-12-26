const composeForm = document.querySelector('.reddit-composer');
const submitButton = composeForm.querySelector('button[type="submit"]');
composeForm.addEventListener('submit', (event) => {
  if (submitButton.disabled) event.preventDefault();
  submitButton.disabled = true;
});
window.addEventListener('pageshow', () => { submitButton.disabled = false; });
