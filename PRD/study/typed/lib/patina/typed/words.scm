;;; What a program writes.  All of it stands for ordinary Scheme, or for nothing.
(define-syntax : (syntax-rules () ((_ name type) (begin))))
;; The name of a type is defined, so that a library can export it, and other typed forms can use it.
(define-syntax define-type
  (syntax-rules ()
    ((_ (name . parameters) . type) (define name (list 'type 'name)))
    ((_ name . type) (define name (list 'type 'name)))))
(define-syntax believe (syntax-rules () ((_ name type . by) (begin))))
(define-syntax define-lemma             ; there is nothing to do: that it can be called says it all
  (syntax-rules () ((_ name type by theorem) (define (name . arguments) (if #f #f)))))
(define-syntax ann (syntax-rules () ((_ e type) e)))
(define-syntax trust (syntax-rules () ((_ e type) e)))
(define (assert ok) (if (not ok) (error "assertion failed")))
