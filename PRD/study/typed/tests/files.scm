(import (scheme base) (scheme write) (patina typed))
(define (show ok?) (display (if ok? "=> accepted" "=> refused")) (newline) (newline))
(show (check-files "files/shapes.sld" "files/use-shapes.scm"))
(show (check-file "../../../../lib/patina/bitvector.sld" "files/bitvector.types"))
