;; parameterize_each.scm - `parameterize`'s loop for a binding that is not a
;; parameter object (#784, #817)
;;
;; R7RS makes anything but a parameter object in `parameterize`'s binding
;; position an error; Patina accepts a procedure a program wrote to act as
;; one, which reads with no argument and sets with one. For a list with one,
;; `%parameterize-swap!` installs nothing itself and has the machine call
;; this loop, which installs each binding in turn, calling such a procedure
;; as the machine calls any (#784).
;;
;; Not a definition in `(scheme base)`, which expands and compiles every
;; form it holds at every start: there it cost about 2.25 M instructions a
;; start on the VM, and as a string the stub read about 1 M. The swap reads
;; this file's text, which `parameters.rs` includes, on its first use on a
;; heap, has the machine evaluate it in an environment of `(scheme base)`'s
;; exports, and keeps the procedure it answers on the heap (#817). One
;; expression, a `let ()` whose value is the loop.
;;
;; Every old value is read before anything is installed, as R7RS 7.3's
;; `parameterize` reads them. So a binding whose read fails, as a number's
;; does, leaves the others alone (#809), and a parameter named twice is put
;; back to what it held before the form (#808).
;;
;; Each install is the before thunk of a `dynamic-wind` around those after it,
;; whose after thunk puts the binding back unless they were all made. A
;; program's setter can raise, escape, or capture a continuation that is
;; entered again later, and whichever it does, the bindings made before its own
;; are in force while it runs and back at their old values once it has been left
;; (#781, #810, #811). An error nothing handles leaves it too (#776).
(let ()
  ;; A parameter object is set raw, past its converter, anything else by
  ;; calling it.
  (define (install! p v)
    (if (not (%parameter-install! p v))
        (p v)))

  ;; Install `vals` into `params`, left to right, and answer the values they
  ;; held: what `%parameterize-swap!` does for parameter objects alone.
  (lambda (params vals)
    (define olds (map (lambda (p) (p)) params))
    (define finished #f)
    (let install-all! ((ps params) (vs vals) (os olds))
      (if (null? ps)
          (set! finished #t)
          (dynamic-wind
            ;; Said again on each entry, since one into a setter comes after
            ;; the bindings were all made.
            (lambda () (install! (car ps) (car vs)) (set! finished #f))
            (lambda () (install-all! (cdr ps) (cdr vs) (cdr os)))
            (lambda () (if (not finished) (install! (car ps) (car os)))))))
    olds))
