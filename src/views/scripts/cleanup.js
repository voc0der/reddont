(function () {
  var form = document.getElementById('cleanup-form');
  // Browsers without event.submitter say which button through its click.
  var clicked;
  form.addEventListener('click', function (event) {
    var button = event.target.closest('button[name="action"]');
    if (button) clicked = button;
  });
  // Confirm before anything starts; the server asks readers
  // without scripts on a page of its own.
  form.addEventListener('submit', function (event) {
    var action = (event.submitter || clicked || {}).value;
    var comments = form.elements.includeComments.checked;
    var whose = form.dataset.account ? 'u/' + form.dataset.account : 'your Reddit account';
    var things = comments ? 'post and comment' : 'post';
    if (action === 'edit' && !form.elements.text.value.trim()) {
      event.preventDefault();
      form.elements.text.focus();
      return;
    }
    var question = action === 'edit'
      ? 'Replace the text of every text ' + things + ' of ' + whose + ' with the text you entered? The old text cannot be brought back.'
      : 'Delete every ' + things + ' of ' + whose + ' on Reddit? This cannot be undone.';
    if (!window.confirm(question)) {
      event.preventDefault();
      return;
    }
    form.elements.confirmed.value = '1';
  });
  // A running job's progress, until it ends.
  var status = document.getElementById('cleanup-status');
  if (!status || !status.dataset.running) return;
  var timer = setInterval(function () {
    fetch('/reddit/cleanup/status', { headers: { Accept: 'application/json' } })
      .then(function (response) { return response.ok ? response.json() : null; })
      .then(function (job) {
        if (!job) return;
        status.textContent = job.summary;
        if (job.state === 'running') return;
        clearInterval(timer);
        delete status.dataset.running;
        var stop = document.getElementById('cleanup-stop');
        if (stop) stop.remove();
        form.querySelectorAll('button[name="action"]').forEach(function (button) { button.disabled = false; });
      })
      .catch(function () {});
  }, 3000);
})();
