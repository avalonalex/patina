;; a library that nobody has checked has a car of its own
(import (scheme base) (scheme write) (only (nobody knows) car))
(display (+ 1 (car '(1))))
