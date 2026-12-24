;;; check-file.scm DECLARATIONS: the second look.  This program loads the kernel
;;; and nothing else of the library, and checks every declaration of a file.
;;; It ends with an error if one is refused.
(import (scheme base) (scheme write) (scheme file) (scheme process-context)
        (patina proof kernel) (patina proof file))
(guard (e ((error-object? e)
           (display (error-object-message e)) (display " ")
           (display (car (error-object-irritants e))) (newline)
           (exit 1)))
  (let ((env (call-with-input-file (cadr (command-line)) check-declarations)))
    (display (length (environment-declarations env)))
    (display " declarations checked") (newline)))
