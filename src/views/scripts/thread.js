function toggleDetails(details_id) {
  var detailsElement = document.getElementById(details_id);
  if (detailsElement) {
    detailsElement.open = !detailsElement.open;
    if (!detailsElement.open) {
      detailsElement.querySelectorAll('video').forEach(function (video) {
        if (window.releaseVideoPlayer) {
          releaseVideoPlayer(video);
        } else {
          video.pause();
        }
      });
    }
  }
}
