function toggleZoom(event) {
  const percentX = event.offsetX / event.target.width;
  const percentY = event.offsetY / event.target.height;
  Array.from(document.getElementsByClassName('media-maximized')).forEach(element => element.classList.toggle('zoom'));
  const moveClientX = (event.target.width * percentX) + event.target.offsetLeft - (event.view.visualViewport.width / 2)
  const moveClientY = (event.target.height * percentY) + event.target.offsetTop - (event.view.visualViewport.height / 2);
  event.target.parentElement.scrollTo(moveClientX, moveClientY);
}
