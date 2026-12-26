if (window.matchMedia('(max-width: 767px)').matches) {
  document.querySelectorAll('.comment[data-fold] > details').forEach(function (details) {
    details.open = false;
  });
}
