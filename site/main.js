// The only script on the site: copy buttons for the code blocks. It makes no network requests.
(function () {
  "use strict";

  var buttons = document.querySelectorAll(".copy");
  if (!navigator.clipboard || !window.isSecureContext) {
    buttons.forEach(function (button) { button.hidden = true; });
    return;
  }

  buttons.forEach(function (button) {
    var timer;
    button.addEventListener("click", function () {
      var code = button.parentElement.querySelector("code");
      if (!code) { return; }
      navigator.clipboard.writeText(code.innerText.trim()).then(function () {
        button.textContent = "Copied";
        clearTimeout(timer);
        timer = setTimeout(function () { button.textContent = "Copy"; }, 1600);
      }, function () {
        button.textContent = "Press ⌘C";
      });
    });
  });
})();
