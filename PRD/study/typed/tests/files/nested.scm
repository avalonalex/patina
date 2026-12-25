;; An included file includes another one, and that one is looked for beside the first.
(import (scheme base) (scheme write))
(include "nested/part.scm")
(write (+ 1 what))
