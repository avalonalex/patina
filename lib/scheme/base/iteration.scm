;; iteration.scm -- Iteration constructs for (scheme base)
;;
;; Iteration construct (R7RS Section 4.2.4)

;; Official R7RS definition using auxiliary pattern with literal "step" marker
;; but for its `letrec`, which is written out: the loop is started by a call,
;; which needs no body of its own (as in a named `let`, `binding.scm`).
(define-syntax do
  (syntax-rules ()
    ((do ((var init step ...) ...)
         (test expr ...)
         command ...)
     ((lambda (loop)
        (set! loop
          (lambda (var ...)
            (if test
                (begin
                  (if #f #f)
                  expr ...)
                (begin
                  command
                  ...
                  (loop (do "step" var step ...)
                        ...)))))
        (loop init ...))
      #f))
    ((do "step" x)
     x)
    ((do "step" x y)
     y)))
