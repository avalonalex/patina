;;; weaken.scm GUARD KERNEL OUT: copy kernel.scm with one guard switched off.
;;; The text to change must be there exactly once, so this fails when the kernel
;;; is edited and nobody looked at what that does to the paradoxes.
;;;
;;; The kernel also checks the recursors it makes, and that check catches two of
;;; these mistakes a second time.  For those two it is switched off as well.
(import (scheme base) (scheme file) (scheme write) (scheme process-context))
(define recursor-check
  '("(check-recursor (with-pending env (list d)) rec type fixed ps cs rules)" "#t"))
(define guards
  `((type-in-type
     ("(mk-sort (level-succ (sort-level t)))"
      "(mk-sort (level-max (level-succ level-zero) (sort-level t)))"))
    (impredicative-type ("(mk-sort (level-imax l1 l2))" "(mk-sort l2)"))
    (field-universe
     ("(refuse \"constructor field is in too large a universe\" cname (binder-name t))" "#f"))
    (positivity
     ("(refuse \"the type occurs to the left of an arrow\" cname (fvar-name x))" "#f"))
    (large-elimination ("(large? (large-elimination? level nindices cs))" "(large? #t)"))
    (proof-irrelevance ("(and (prop? env type)" "(and #t"))
    (own-index ("(and (pair? is) (or (mentions? (car is) name) (any (cdr is))))" "#f"))
    (parameters
     ("(def-eq? env (apply-term (term-head t) (list-prefix args nps)) self-ps)" "#t")
     ,recursor-check)
    (own-type
     ("(let ((indices (self-application env t name self-ps nindices)))"
      "(let ((indices (or (self-application env t name self-ps nindices) '())))")
     ,recursor-check)
    (undeclared-universe ("(refuse \"undeclared universe parameter\" name p)" "#f"))
    (declared-twice ("(if (environment-ref env name) (refuse \"already declared\" name))" "#f"))
    (standard-equality ("(if (not (standard-equality? env))" "(if #f"))))

(define (read-text file)
  (call-with-input-file file
    (lambda (p)
      (let loop ((acc '()))
        (let ((s (read-string 4096 p)))
          (if (eof-object? s) (apply string-append (reverse acc)) (loop (cons s acc))))))))
(define (find text part from)
  (let ((n (string-length part)) (end (string-length text)))
    (let loop ((i from))
      (cond ((> (+ i n) end) #f)
            ((and (char=? (string-ref text i) (string-ref part 0))
                  (string=? (substring text i (+ i n)) part)) i)
            (else (loop (+ i 1)))))))
(define (change text guard from to)
  (let ((at (find text from 0)))
    (if (not at) (error "the text of this guard is not in the kernel" guard))
    (if (find text from (+ at 1)) (error "the text of this guard is in the kernel twice" guard))
    (string-append (substring text 0 at) to
                   (substring text (+ at (string-length from)) (string-length text)))))

(define args (command-line))
(define guard-name (string->symbol (list-ref args 1)))
(define entry (or (assq guard-name guards) (error "no such guard" guard-name)))
(define weakened
  (let loop ((text (read-text (list-ref args 2))) (changes (cdr entry)))
    (if (null? changes)
        text
        (loop (change text guard-name (car (car changes)) (cadr (car changes))) (cdr changes)))))
(call-with-output-file (list-ref args 3) (lambda (p) (write-string weakened p)))
