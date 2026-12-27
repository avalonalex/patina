;;; Checks the types in programs and libraries, and runs none of them (#1304):
;;;
;;;   patina scripts/typed/check.scm [-I FOLDER]... FILE...
;;;
;;; A FILE.types is for the file before it; one that has the name of its file, as shapes.types for
;;; shapes.sld, is found by itself.  Libraries that a file imports are looked for beside it, in each
;;; FOLDER, and in the lib/ of this checkout.  The exit status is 0 if everything is accepted, 1 if
;;; something is refused, and 2 if there is no file to check.
;;; PRD/typed/TYPED_DESIGN.md, chapter 19, says what `accepted` means.
(import (scheme base) (scheme process-context) (scheme write) (patina typed files))
(define (folder-of file)                ; with the / at its end
  (let next ((n (string-length file)))
    (if (or (= n 0) (char=? #\/ (string-ref file (- n 1)))) (string-copy file 0 n) (next (- n 1)))))
(define (check args folders)
  (cond ((and (pair? args) (pair? (cdr args)) (equal? "-I" (car args)))
         (check (cddr args) (cons (cadr args) folders)))
        ((or (null? args) (equal? "-I" (car args)))
         (display "usage: patina scripts/typed/check.scm [-I FOLDER]... FILE..." (current-error-port))
         (newline (current-error-port))
         2)
        (else
         (parameterize ((library-folders
                         (reverse (cons (string-append (folder-of (car (command-line))) "../../lib") folders))))
           (if (apply check-files args) 0 1)))))
(exit (check (cdr (command-line)) '()))
